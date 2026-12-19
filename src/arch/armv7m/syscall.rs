//! Cortex-M 的用户态系统调用包装：`svc 0` + 寄存器约定。
//!
//! # 约定（端口 ABI，本文件与 `task.rs::SVCall` 必须一致）
//!
//! | 项 | 约定 |
//! | --- | --- |
//! | 陷入指令 | `svc 0`（立即数不用；服务号走寄存器，避免立即数宽度限制） |
//! | 服务号 | `r12` |
//! | 参数 | `r0`（`a0`）、`r1`（`a1`） |
//! | 返回 | `SVCall` 处理器把结果写到异常帧的 `r0` 槽；`svc` 返回后 `r0` = 返回值 |
//! | 其它寄存器 | 硬件自动保存/恢复，处理器不改写 → 对调用者透明 |
//!
//! 选择 `r12` 放服务号而不是 `r7` 等：`r12`（IP）是 AAPCS 的调用内暂存寄存器，
//! 编译器不会用它跨调用保存活值；在 `asm!` 里用 `inout("r12")` 声明后，编译器
//! 自行处理好它。`svc` 是异常进入，硬件把 `r12` 存进异常帧，处理器从帧里读。

use core::arch::asm;

use crate::kernel::syscall::{
    SYS_EXIT, SYS_LOCK, SYS_Q_RECV, SYS_Q_SEND, SYS_REPORT, SYS_RETRY, SYS_SEM_GIVE, SYS_SEM_TAKE,
    SYS_UNLOCK, SYS_WRITE, SYS_YIELD,
};

/// 发起一次系统调用。返回内核写入 `r0` 的结果。
///
/// # 安全性
///
/// 只能在任务线程上下文中调用；内核会把 `nr`/`a0` 当成不可信输入校验（未知服务号
/// 返回 `SYS_EINVAL`）。本函数不传指针，因此没有"内核解引用用户指针"的风险。
#[inline]
pub unsafe fn syscall(nr: u32, a0: u32, a1: u32) -> isize {
    let ret: isize;
    // SAFETY: `svc 0` 进入 SVCall 处理器；它只修改异常帧里的 r0（返回值）与调度状态，
    // 其余寄存器由硬件保存/恢复。r1 是第二个参数，处理器只读不写。
    unsafe {
        asm!(
            "svc 0",
            inout("r12") nr => _,
            inout("r0") a0 => ret,
            inout("r1") a1 => _,
            options(nostack),
        );
    }
    ret
}

/// `SYS_YIELD`：让出 CPU。
#[inline]
pub fn yield_now() -> isize {
    // SAFETY: 见 [`syscall`]。
    unsafe { syscall(SYS_YIELD, 0, 0) }
}

/// `SYS_REPORT`：向内核结果槽上报一个值。
#[inline]
pub fn report(value: u32) -> isize {
    // SAFETY: 见 [`syscall`]。
    unsafe { syscall(SYS_REPORT, value, 0) }
}

/// `SYS_WRITE(ptr, len)`：把调用者栈上的缓冲区交给内核（内核校验范围后拷入捕获缓冲）。
/// 成功返回拷贝的字节数，非法返回负数。
#[inline]
pub fn write(ptr: u32, len: u32) -> isize {
    // SAFETY: 见 [`syscall`]；指针是否合法由内核校验。
    unsafe { syscall(SYS_WRITE, ptr, len) }
}

/// `SYS_LOCK(id)`：获取用户态互斥锁（可能阻塞；成功返回 0，非法 id 返回 -1）。
#[inline]
pub fn lock(id: u32) -> isize {
    // SAFETY: 见 [`syscall`]；`id` 由内核校验。
    unsafe { syscall(SYS_LOCK, id, 0) }
}

/// `SYS_UNLOCK(id)`：释放用户态互斥锁（成功 0；非法 id 或非持有者返回 -1）。
#[inline]
pub fn unlock(id: u32) -> isize {
    // SAFETY: 见 [`syscall`]；`id` 与所有权由内核校验。
    unsafe { syscall(SYS_UNLOCK, id, 0) }
}

/// `SYS_SEM_TAKE(id)`：取一个信号量计数。若内核表示"已阻塞过，请重试"（[`SYS_RETRY`]），
/// 在用户态重新发起调用（可能被更高优先级任务抢先取走，所以唤醒≠拿到）。
#[inline]
pub fn sem_take(id: u32) -> isize {
    loop {
        // SAFETY: 见 [`syscall`]；`id` 由内核校验。
        let r = unsafe { syscall(SYS_SEM_TAKE, id, 0) };
        if r != SYS_RETRY {
            return r;
        }
    }
}

/// `SYS_SEM_GIVE(id)`：释放一个信号量计数（唤醒最高有效优先级等待者）。
#[inline]
pub fn sem_give(id: u32) -> isize {
    // SAFETY: 见 [`syscall`]；`id` 由内核校验。
    unsafe { syscall(SYS_SEM_GIVE, id, 0) }
}

/// `SYS_Q_SEND(id, value)`：向用户态 IPC 队列发送消息；被内核告知"已阻塞过，请重试"时循环重试。
#[inline]
pub fn q_send(id: u32, value: u32) -> isize {
    loop {
        // SAFETY: 见 [`syscall`]；`id`/`value` 由内核校验。
        let r = unsafe { syscall(SYS_Q_SEND, id, value) };
        if r != SYS_RETRY {
            return r;
        }
    }
}

/// `SYS_Q_RECV(id)`：从用户态 IPC 队列接收消息；空时阻塞一次后由包装重试，直到取到或出错。
#[inline]
pub fn q_recv(id: u32) -> isize {
    loop {
        // SAFETY: 见 [`syscall`]；`id` 由内核校验。
        let r = unsafe { syscall(SYS_Q_RECV, id, 0) };
        if r != SYS_RETRY {
            return r;
        }
    }
}

/// `SYS_EXIT`：退出当前任务（正常不返回）。
#[inline]
pub fn exit(code: u32) -> isize {
    // SAFETY: 见 [`syscall`]。
    unsafe { syscall(SYS_EXIT, code, 0) }
}
