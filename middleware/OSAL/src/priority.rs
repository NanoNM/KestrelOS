//! OSAL 公共任务优先级类型。
//!
//! # 设计解释
//!
//! | 设计 | 原因 |
//! | --- | --- |
//! | `u8` | 提供 256 个抽象优先级，足够覆盖常见 OS 优先级级数 |
//! | 私有字段 | 防止外部直接改内部状态 |
//! | 数值越大越高 | 统一 OSAL 语义（与 FreeRTOS/Zephyr 的习惯一致，也与 KestrelOS Kernel 一致） |
//! | `Ord` | 可以直接比较优先级 |
//! | `const fn` | 支持编译期定义优先级 |
//!
//! # Adapter 如何映射
//!
//! 示意（不是固定算法，实际映射由 Adapter 依据 Kernel 的优先级范围决定）：
//!
//! | OSAL | KestrelOS Kernel |
//! | --- | --- |
//! | 0 | Kernel 最低优先级 |
//! | 64 | Kernel 中低优先级 |
//! | 128 | Kernel 中高优先级 |
//! | 255 | Kernel 最高优先级 |
//!
//! 如果底层 OS 只支持 32 级优先级，Adapter 必须进行映射或返回
//! [`crate::OsalError::InvalidParameter`]，**不能静默接受超出范围的值**。
//!
//! # 当前设计边界（不做的事）
//!
//! - 不提供 `Default`：默认优先级是策略，不是契约；
//! - 不提供 OS 专属优先级常量；
//! - 不提供自动映射算法（它属于 Adapter）；
//! - 不描述调度策略（抢占/时间片属于 OS，不属于 OSAL）。

/// OSAL 统一任务优先级。
///
/// 数值越大，优先级越高。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Priority(u8);

impl Priority {
    /// 最低优先级。
    pub const LOWEST: Self = Self(0);

    /// 最高优先级。
    pub const HIGHEST: Self = Self(u8::MAX);

    /// 创建优先级。
    pub const fn new(value: u8) -> Self {
        Self(value)
    }

    /// 获取优先级数值。
    pub const fn value(self) -> u8 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_follows_numeric_value() {
        assert!(Priority::HIGHEST > Priority::LOWEST);
        assert!(Priority::new(10) > Priority::new(9));
        assert_eq!(Priority::new(5).value(), 5);
        assert_eq!(Priority::LOWEST.value(), 0);
        assert_eq!(Priority::HIGHEST.value(), u8::MAX);
    }
}
