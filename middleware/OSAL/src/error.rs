//! OSAL 公共错误类型。
//!
//! 约定（`design.md` §4）：
//!
//! - 所有 OSAL 接口失败都返回同一个 [`OsalError`]，不泄露任何 OS 私有错误码；
//! - 适配器必须把底层错误**归一化**到这里的语义，禁止新增"仅本 OS 有意义"的变体；
//! - 失败意味着"操作没有发生"（超时不写消息、加锁失败不持有锁）；
//! - 不支持的能力必须返回 [`OsalError::NotSupported`]，并与
//!   [`crate::Capabilities`] 的声明保持一致（可用 [`crate::conformance::audit`] 机械检查）。

/// OSAL 统一错误类型。
///
/// 不需要 OS 有任何错误码体系——每个变体都是"OSAL 语义"的失败原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OsalError {
    /// 参数非法：尺寸为 0、超过容量上限、对齐不是 2 的幂、`max < initial` 等。
    InvalidParameter,

    /// 句柄无效：槽位越界、已释放、代号（generation）不匹配，或为
    /// [`crate::ObjectHandle::INVALID`]。
    InvalidHandle,

    /// 资源耗尽：适配器的固定容量池已满（对象数量上限、栈块上限、队列容量上限）。
    ///
    /// 与 [`OsalError::NotSupported`] 的区别：本错误表示"OS 支持该能力但没有空位，
    /// 稍后在资源释放后重试可能成功"。
    ResourceExhausted,

    /// 阻塞操作在超时内没有完成。
    ///
    /// 返回本错误时**操作没有发生**：消息未入队、锁未持有、信号量未减一。
    Timeout,

    /// 非阻塞操作当前无法完成（队列满/空、事件条件未满足、互斥锁已被占用）。
    ///
    /// 稍后重试可能成功；调用方不需要区分具体原因来保证正确性。
    WouldBlock,

    /// 对象已关闭（或已销毁）：等待者已被唤醒，后续操作继续失败。
    Closed,

    /// 本 OS / 本适配器不支持该能力。
    ///
    /// 必须与 [`crate::Capabilities`] 的声明一致：声明了不支持 ⇒ 相应调用返回本错误；
    /// 声明了支持 ⇒ 返回本错误视为适配器缺陷。
    NotSupported,

    /// 当前执行上下文不允许该调用。
    ///
    /// 典型情形：在 ISR 里做阻塞等待（延时、限时加锁、阻塞收消息）、在 ISR 里创建任务。
    /// 调用方应先用 [`crate::CriticalOps::in_isr`] 判断上下文。
    WrongContext,

    /// 权限不足。
    ///
    /// 典型情形：非持有者解锁互斥锁、非特权任务调用特权接口、ISR 里调用仅限任务的操作。
    PermissionDenied,

    /// 必然自锁：重复加锁非递归互斥锁、等待（或删除）自己所在的对象等。
    ///
    /// 适配器能检测时返回本错误；不能检测时**不得**假装成功。
    Deadlock,

    /// 适配器内部错误：不变式被破坏（表损坏、状态不一致）。
    ///
    /// 这是缺陷信号，不是正常控制流；Middleware 应上报告警而不是重试。
    Internal,
}

impl OsalError {
    /// 稳定的短名（诊断输出/日志用）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidParameter => "InvalidParameter",
            Self::InvalidHandle => "InvalidHandle",
            Self::ResourceExhausted => "ResourceExhausted",
            Self::Timeout => "Timeout",
            Self::WouldBlock => "WouldBlock",
            Self::Closed => "Closed",
            Self::NotSupported => "NotSupported",
            Self::WrongContext => "WrongContext",
            Self::PermissionDenied => "PermissionDenied",
            Self::Deadlock => "Deadlock",
            Self::Internal => "Internal",
        }
    }

    /// 是否"稍后重试可能成功"。
    ///
    /// 只对可重试的瞬时失败返回 `true`；`NotSupported`/`WrongContext`/`InvalidParameter`
    /// 这类**编程错误**永不重试。
    pub const fn is_retryable(self) -> bool {
        matches!(self, Self::WouldBlock | Self::ResourceExhausted | Self::Timeout)
    }
}

impl core::fmt::Display for OsalError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl core::error::Error for OsalError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryable_classification() {
        assert!(OsalError::WouldBlock.is_retryable());
        assert!(OsalError::ResourceExhausted.is_retryable());
        assert!(OsalError::Timeout.is_retryable());

        // 编程错误/不可恢复错误不能重试。
        assert!(!OsalError::NotSupported.is_retryable());
        assert!(!OsalError::WrongContext.is_retryable());
        assert!(!OsalError::InvalidParameter.is_retryable());
        assert!(!OsalError::InvalidHandle.is_retryable());
        assert!(!OsalError::Deadlock.is_retryable());
        assert!(!OsalError::Internal.is_retryable());
    }

    #[test]
    fn display_and_as_str_agree() {
        use core::fmt::Write as _;

        // no_std 环境没有 String：手工写入固定缓冲区比较。
        let mut buf = FixedBuf::new();
        write!(&mut buf, "{}", OsalError::Timeout).unwrap();
        assert_eq!(buf.as_str(), "Timeout");
        assert_eq!(OsalError::Timeout.as_str(), "Timeout");
    }

    /// 只在测试里用到的最小定长缓冲。
    struct FixedBuf {
        bytes: [u8; 64],
        len: usize,
    }

    impl FixedBuf {
        fn new() -> Self {
            Self {
                bytes: [0; 64],
                len: 0,
            }
        }

        fn as_str(&self) -> &str {
            core::str::from_utf8(&self.bytes[..self.len]).unwrap()
        }
    }

    impl core::fmt::Write for FixedBuf {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let bytes = s.as_bytes();
            if self.len + bytes.len() > self.bytes.len() {
                return Err(core::fmt::Error);
            }
            self.bytes[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
            Ok(())
        }
    }
}
