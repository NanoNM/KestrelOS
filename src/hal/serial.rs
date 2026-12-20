//! 同步串口 trait（HAL 自研门面）。
//!
//! `embedded-hal` 1.0 已不再提供 `serial` 模块（0.2 的 `Read`/`Write` 被移除，方向改为
//! `embedded-io` 的非阻塞 `Read`/`Write`）。本项目环境无 `embedded-io` crate 可用，因此按同样的
//! 形状自研最小阻塞同步串口 trait：`Read::read` / `Write::write` / `Write::flush`，返回实际字节数，
//! 超时或帧错误通过 [`Error`] 报告。平台实现见 [`super::stm32f4::Serial`]（USART 轮询），
//! mock 见 [`super::mock::MockUart`]。

/// 串口错误类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// 其它错误。
    Other,
    /// 超时（读等待超过自旋上限）。
    Timeout,
    /// 帧错误（FE）。
    Framing,
    /// 噪声（NE）。
    Noise,
    /// 溢出（ORE）。
    Overrun,
    /// 校验错误（PE）。
    Parity,
}

impl core::fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let s = match self {
            ErrorKind::Other => "other",
            ErrorKind::Timeout => "timeout",
            ErrorKind::Framing => "framing",
            ErrorKind::Noise => "noise",
            ErrorKind::Overrun => "overrun",
            ErrorKind::Parity => "parity",
        };
        f.write_str(s)
    }
}

/// 串口错误 trait。
pub trait Error: core::fmt::Debug {
    /// 转成通用错误类别。
    fn kind(&self) -> ErrorKind;
}

impl Error for ErrorKind {
    fn kind(&self) -> ErrorKind {
        *self
    }
}

impl Error for core::convert::Infallible {
    fn kind(&self) -> ErrorKind {
        match *self {}
    }
}

/// 只声明错误类型。
pub trait ErrorType {
    /// 错误类型。
    type Error: Error;
}

impl<T: ErrorType> ErrorType for &mut T {
    type Error = T::Error;
}

/// 阻塞读。
pub trait Read: ErrorType {
    /// 读取若干字节到 `buf`，返回实际读到的字节数（`Ok(0)` 表示对端已无数据/端口关闭）。
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error>;
}

/// 阻塞写。
pub trait Write: ErrorType {
    /// 写出一段字节，返回实际写出的字节数。
    fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error>;
    /// 等最后一个字节移位完成（USART TC）。
    fn flush(&mut self) -> Result<(), Self::Error>;
}
