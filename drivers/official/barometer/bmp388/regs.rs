//! BMP388 寄存器配置与协议常量
//! 
//! writer NanoNM（人类） 2026年12月25日16点02分
//! 

// --------------------------
// 寄存器
// 寄存器 类型 = 地址
// --------------------------
/// 芯片 ID
pub const REG_CHIP_ID:u8 = 0x00;
/// 芯片err寄存器
pub const REG_ERR_REG:u8 = 0x02;
/// 数据状态寄存器
pub const REG_STATUS:u8 = 0x03;
/// 气压最低字节
pub const REG_PRESS_XLSB:u8 = 0x04;
/// 温度最低字节
pub const REG_TEMP_XLSB:u8 = 0x07;
/// 电源
pub const REG_PWR_CTRL:u8 = 0x1B;
/// 过采样配置
pub const REG_OSR:u8 = 0x1C;
/// 输出速率配置
pub const REG_ODR: u8 = 0x1D;
/// IIR滤波
pub const REG_CONFIG:u8 = 0x1F;
/// 校准参数起始地址
pub const REG_CALIB_DATA:u8 = 0x31;
/// 命令寄存器
pub const REG_CMD:u8 = 0x7E;

// ----------------
// 常量
// ----------------
// todo!("避免无意义常量 暂时保留");
pub const CHIP_ID_VALUE:u8 = 0x50;
pub const CMD_SOFT_RESET:u8 = 0xB6;
pub const CMD_NOP:u8 = 0x00 ;

/// 压力原始数据长度
pub const RAW_PRESS_LEN: usize = 3;
/// 温度原始数据长度
pub const RAW_TEMP_LEN: usize = 3;
/// 校准数据长度
pub const CALIB_DATA_LEN: usize = 21;

//-----------------
//masks
//-----------------
pub const PWR_CTRL_MODE_MASK:u8 = 0b0011_0000;
pub const PWR_CTRL_TEMP_EN:u8 = 0b0000_0010;
pub const PWR_CTRL_PRESS_EN:u8 = 0b0000_0001;
pub const OSR_TEMP_MASK:u8 = 0b0011_1000;
pub const OSR_PRESS_MASK:u8 = 0b0000_0111;
pub const ODR_MASK:u8 = 0b0001_1111;
pub const CONFIG_IIR_FILTER_MASK:u8 = 0b0000_1110;
pub const STATUS_CMD_RDY:u8 = 0b0001_0000;
pub const STATUS_DRDY_PRESS:u8 = 0b0010_0000;
pub const STATUS_DRDY_TEMP:u8 = 0b0100_0000;



