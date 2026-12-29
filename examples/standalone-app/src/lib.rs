//! 独立 Cargo 应用示例（KestrelOS 外部依赖方）。
//!
//! 本文件**不进入** `kestrel` crate 的编译：它是"外部应用只通过公开 API 接入"的验证工程。
//! 能编译通过就说明公开边界是够用的——如果本文件需要 `kestrel` 的内部路径才能写出来，
//! 那说明 API 边界有洞，应当修 `kestrel` 而不是在这里绕过。
//!
//! 覆盖的公开面（对应任务书 §六"独立 Cargo 项目能够依赖 KestrelOS、Board 和 Driver"）：
//!
//! | 用到的模块 | 作用 |
//! | --- | --- |
//! | [`kestrel::hal`] | HAL trait（`SpiDevice`、`DelayNs`、`I2c`）|
//! | [`kestrel::drivers::official`] | 芯片无关驱动（JEDEC ID、BMP388）|
//! | [`kestrel::board`] | XH-H743 板级资源（`HAL_DELAY`、设备描述表）|
//! | [`kestrel::storage`] | VFS / 文件系统引擎 / NAND 管理 / 参数存储 |
//! | [`kestrel::tasks`] | 任务与时间门面 |

#![no_std]

use kestrel::hal::{DelayNs, SpiDevice};

/// 用 HAL 的 `SpiDevice` trait 调用官方驱动（读 SPI NOR 的 JEDEC ID）。
///
/// 驱动不依赖任何具体 MCU：传入的 `dev` 可以是真实 SPI NOR 的 HAL 句柄，
/// 也可以是 `kestrel::hal::mock::MockSpiBus`（测试桩）。
pub fn read_nor_jedec<D: SpiDevice<u8>>(
    dev: &mut D,
) -> Result<kestrel::drivers::official::jedec_id::JedecId, D::Error> {
    kestrel::drivers::official::jedec_id::read(dev)
}

/// 用 Board 提供的延时句柄（`board::HAL_DELAY`）实现 `embedded-hal::delay::DelayNs` 调用。
pub fn board_delay(us: u32) {
    let mut delay = kestrel::board::HAL_DELAY;
    delay.delay_us(us);
}

/// 读 BMP388 的芯片 ID（经 HAL 的 `embedded_hal::i2c::I2c` trait + Board 的延时句柄）。
///
/// 演示"外部应用如何拿官方驱动构造句柄"：驱动自己的 `Config`/`Error` 类型全部公开。
pub fn bmp388_identify<I2C>(
    i2c: I2C,
) -> Result<kestrel::drivers::official::bmp388::Identity, kestrel::drivers::official::bmp388::Error<I2C::Error>>
where
    I2C: kestrel::hal::I2cTarget,
{
    // 配置校验失败属于"调用方传了非法配置"，与总线错误不同类：这里显式区分。
    let mut dev = match kestrel::drivers::official::bmp388::Bmp388::new(
        i2c,
        kestrel::board::HAL_DELAY,
        kestrel::drivers::official::bmp388::Config::default(),
    ) {
        Ok(dev) => dev,
        Err(config_error) => {
            return Err(kestrel::drivers::official::bmp388::Error::Config(
                config_error,
            ));
        }
    };
    dev.identify()
}

/// 存储子系统：VFS 路径规范化（无设备也能验证的纯逻辑）。
pub fn vfs_path_ok(path: &str) -> bool {
    kestrel::storage::vfs::normalize(path).is_ok()
}

/// 存储子系统：NAND 管理模块的最小可构造实例（`RamNand` 模拟介质，仅用于编译期验证公开边界）。
pub fn nand_bad_block_count() -> Option<u32> {
    // `NandFtl::mount` 需要 `&mut` 介质；这里只取类型可见性（不实际挂载）。
    let mut nand = kestrel::storage::nand::RamNand::<8>::new();
    use kestrel::storage::nand::NandMedia;
    nand.mark_factory_bad(3);
    let bad = (0..nand.block_count()).filter(|&b| nand.is_factory_bad(b)).count();
    Some(bad as u32)
}

/// 内核门面：当前节拍（调度器未启动时为 0）。
pub fn current_ticks() -> u32 {
    kestrel::tasks::ticks()
}
