//! BMP388 校验/校准
//! 
//! writer NanoNM（人类） 2026年12月25日16点30分
//! 补偿算法来自 https://www.bosch-sensortec.com/media/boschsensortec/downloads/datasheets/bst-bmp388-ds001.pdf?utm_source=chatgpt.com#page=55

/// 校准数据 来自i2c读取芯片内部 存储非原始数据
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationData {
    pub t1: f32,
    pub t2: f32,
    pub t3: f32,

    pub p1: f32,
    pub p2: f32,
    pub p3: f32,
    pub p4: f32,
    pub p5: f32,
    pub p6: f32,
    pub p7: f32,
    pub p8: f32,
    pub p9: f32,
    pub p10: f32,
    pub p11: f32,

    pub is_init: bool,
}

/// 实现
impl CalibrationData{
    /// 初始化结构体 从i2c读取的原始数据填充结构体
    pub fn from_bytes(data: &[u8; 21]) -> Self {
    Self {
        // 温度校准系数
        t1: u16::from_le_bytes([data[0], data[1]]) as f32 * 256.0,
        t2: u16::from_le_bytes([data[2], data[3]]) as f32 / 1.073741824e9,
        t3: data[4] as i8 as f32 / 2.8147498e14,

        // 压力校准系数
        p1: (i16::from_le_bytes([data[5], data[6]]) as f32 - 16384.0)
            / 1.048576e6,
        p2: (i16::from_le_bytes([data[7], data[8]]) as f32 - 16384.0)
            / 5.36870912e8,
        p3: data[9] as i8 as f32 / 4.294967296e9,
        p4: data[10] as i8 as f32 / 1.37438953472e11,
        p5: u16::from_le_bytes([data[11], data[12]]) as f32 * 8.0,
        p6: u16::from_le_bytes([data[13], data[14]]) as f32 / 64.0,
        p7: data[15] as i8 as f32 / 256.0,
        p8: data[16] as i8 as f32 / 32768.0,
        p9: i16::from_le_bytes([data[17], data[18]]) as f32 / 2.8147498e14,
        p10: data[19] as i8 as f32 / 2.8147498e14,
        p11: data[20] as i8 as f32 / 3.6893488e19,

        is_init: true,
    }
}// todo!("先用f32 后续优化实时性可以改为i32");
    /// 温度补偿
    pub fn compensate_temper (&self, raw_temp: u32) -> f32{
        let partial_d1 = raw_temp as f32 - self.t1 as f32;
        let partial_d2 = partial_d1 * self.t2 as f32;

        partial_d2 + (partial_d1 * partial_d1) * self.t3 as f32
    }
    
    /// 气压补偿
    pub fn compensate_pressure (&self, raw_press: u32, t_lin:f32) -> f32 {
        let mut p1:f32 = self.p6 as f32 * t_lin;
        let mut p2:f32 = self.p7 as f32 * (t_lin * t_lin);
        let mut p3:f32 = self.p8 as f32 * (t_lin * t_lin * t_lin);

        let po:f32 = self.p5 as f32 + p1+ p2 + p3;

        p1 = self.p2 as f32 * t_lin;
        p2 = self.p3 as f32 * (t_lin * t_lin);
        p3 = self.p4 as f32 * (t_lin * t_lin * t_lin);
        let po2:f32 = raw_press as f32 * (self.p1 + p1 + p2 + p3);

        p1 = raw_press as f32 * raw_press as f32;
        p2 = self.p9 + self.p10 * t_lin;
        p3 = p1 * p2;
        let p4:f32 = p3 + (raw_press as f32 * raw_press as f32 * raw_press as f32) * self.p11;
        po + po2 + p4
    }
}
