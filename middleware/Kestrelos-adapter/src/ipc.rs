//! OSAL `IpcOps` 的 KestrelOS 映射（静态类型槽方案，design.md §7.5 方案 A）。
//!
//! # 消息编码
//!
//! 内核队列的槽宽是 `u32` 字（`Queue<CAP, WORDS>`），OSAL 的消息是字节切片。约定：
//!
//! - **首字 = 有效载荷长度（字节）**；
//! - 载荷从第 2 个字开始按小端字节序紧排（字节 `i` 位于字 `1 + i/4` 的第 `i%4` 字节）；
//! - 有效载荷容量 = `WORDS * 4 - 4` 字节。
//!
//! 因此 `slot_bytes` 会向上取整到最近的 `WORDS` 档位，实际容量由
//! [`IpcOps::queue_slot_bytes`] 报告；超出上限的 `capacity`/`slot_bytes` 拒绝为
//! `InvalidParameter`。
//!
//! # 容量档位（编译期定长、每档 1 个对象）
//!
//! | 条数档位 `CAP` | 消息字数档位 `WORDS`（→ 载荷字节） |
//! | --- | --- |
//! | 1 / 4 / 8 | 2→4 B、4→12 B、8→28 B、16→60 B |
//!
//! 共 12 个静态队列对象（`Queue<T>` 各一个），总消息区约 1.5 KiB；用尽后
//! `queue_create` 返回 `ResourceExhausted`。内核队列只能 `close`、不能删除（关闭是
//! 永久的），所以每个槽位是**一次性**的：`IPC_DELETE` 不声明，`queue_delete`
//! 恒返回 `NotSupported`。
//!
//! # 超时
//!
//! 内核的阻塞收发以"绝对 tick 截止时间"只计算一次预算，唤醒重试只等剩余预算，
//! 与 OSAL 的"等待预算"语义一致；`Timeout::NoWait` 映射 `Immediate`，`Forever`
//! 映射 `Forever`，有限时长按 `Timeout::to_ticks` 向上取整到节拍。
//!
//! # ISR
//!
//! `try_send` / `try_receive` 只走内核的 ISR 安全非阻塞路径（临界区 + 常量时间拷贝），
//! 因此声明 `IPC_FROM_ISR`；阻塞收发与 `close` 在 ISR 中返回 `WrongContext`。

use kestrel_osal::{IpcOps, OsalError, QueueHandle, QueueStats, Timeout};

use kestrel::kernel::ipc::{Queue, RecvError, SendError, Timeout as KernelTimeout, WaitError};

use super::adapter::KestrelAdapter;
use super::resources::{HandlePool, in_isr};
use super::time::kernel_timeout;

/// 消息最大字数（最高档位）。
const MAX_WORDS: usize = 16;
/// 静态队列对象总数（3 个条数档位 × 4 个字宽档位）。
pub(crate) const QUEUE_SLOTS: usize = 12;
const CAPACITY_TIERS: [usize; 3] = [1, 4, 8];
const WORD_TIERS: [usize; 4] = [2, 4, 8, 16];

/// 队列句柄表（槽位号 = 形状档位组合，见 `queue_table!`）。
pub(crate) static QUEUES: HandlePool<QUEUE_SLOTS> = HandlePool::new();

/// 取前 `W` 个字。
fn prefix<const W: usize>(words: &[u32; MAX_WORDS]) -> &[u32; W] {
    // 长度在编译期确定，`try_into` 必然成功。
    words[..W].try_into().unwrap()
}

macro_rules! queue_table {
    ($( ($variant:ident, $name:ident) => ($cap:literal, $words:literal, $slot:literal) ),+ $(,)?) => {
        $(
            static $name: Queue<$cap, $words> = Queue::new();
        )+

        /// 一个静态队列对象（按形状区分；槽位号与形状一一对应）。
        #[derive(Clone, Copy)]
        enum QueueRef {
            $( $variant(&'static Queue<$cap, $words>), )+
        }

        impl QueueRef {
            fn for_slot(slot: usize) -> Option<Self> {
                match slot {
                    $( $slot => Some(QueueRef::$variant(&$name)), )+
                    _ => None,
                }
            }

            fn shape(self) -> (usize, usize) {
                match self {
                    $( QueueRef::$variant(_) => ($cap, $words), )+
                }
            }

            fn capacity(self) -> usize {
                self.shape().0
            }

            fn payload_bytes(self) -> usize {
                let (_, words) = self.shape();
                words * 4 - 4
            }

            fn len(self) -> usize {
                match self {
                    $( QueueRef::$variant(q) => q.len(), )+
                }
            }

            fn is_closed(self) -> bool {
                match self {
                    $( QueueRef::$variant(q) => q.is_closed(), )+
                }
            }

            fn full_events(self) -> u32 {
                match self {
                    $( QueueRef::$variant(q) => q.full_events(), )+
                }
            }

            fn sent_count(self) -> u32 {
                match self {
                    $( QueueRef::$variant(q) => q.sent_count(), )+
                }
            }

            fn received_count(self) -> u32 {
                match self {
                    $( QueueRef::$variant(q) => q.received_count(), )+
                }
            }

            fn close(self) {
                match self {
                    $( QueueRef::$variant(q) => q.close(), )+
                }
            }

            fn try_send(self, words: &[u32; MAX_WORDS]) -> Result<(), SendError> {
                match self {
                    $( QueueRef::$variant(q) => q.try_send(prefix::<$words>(words)), )+
                }
            }

            fn try_receive(self, out: &mut [u32; MAX_WORDS]) -> Result<(), RecvError> {
                match self {
                    $( QueueRef::$variant(q) => {
                        let mut buf = [0u32; $words];
                        q.try_receive(&mut buf)?;
                        out[..$words].copy_from_slice(&buf);
                        Ok(())
                    } )+
                }
            }

            fn send(self, words: &[u32; MAX_WORDS], timeout: KernelTimeout) -> Result<(), WaitError> {
                match self {
                    $( QueueRef::$variant(q) => q.send(prefix::<$words>(words), timeout), )+
                }
            }

            fn receive(
                self,
                out: &mut [u32; MAX_WORDS],
                timeout: KernelTimeout,
            ) -> Result<(), WaitError> {
                match self {
                    $( QueueRef::$variant(q) => {
                        let mut buf = [0u32; $words];
                        q.receive(&mut buf, timeout)?;
                        out[..$words].copy_from_slice(&buf);
                        Ok(())
                    } )+
                }
            }
        }
    };
}

queue_table! {
    (Q1W2,  Q_1_2)  => (1, 2, 0),
    (Q1W4,  Q_1_4)  => (1, 4, 1),
    (Q1W8,  Q_1_8)  => (1, 8, 2),
    (Q1W16, Q_1_16) => (1, 16, 3),
    (Q4W2,  Q_4_2)  => (4, 2, 4),
    (Q4W4,  Q_4_4)  => (4, 4, 5),
    (Q4W8,  Q_4_8)  => (4, 8, 6),
    (Q4W16, Q_4_16) => (4, 16, 7),
    (Q8W2,  Q_8_2)  => (8, 2, 8),
    (Q8W4,  Q_8_4)  => (8, 4, 9),
    (Q8W8,  Q_8_8)  => (8, 8, 10),
    (Q8W16, Q_8_16) => (8, 16, 11),
}

/// 句柄 → 静态队列对象。
fn resolve(queue: QueueHandle) -> Result<QueueRef, OsalError> {
    let slot = QUEUES
        .slot_of(queue.raw())
        .ok_or(OsalError::InvalidHandle)?;
    QueueRef::for_slot(slot).ok_or(OsalError::InvalidHandle)
}

/// 把字节载荷编码成内核消息字（首字 = 长度）。
fn encode(msg: &[u8], words: &mut [u32; MAX_WORDS]) {
    words.fill(0);
    words[0] = msg.len() as u32;
    for (chunk_index, chunk) in msg.chunks(4).enumerate() {
        let mut word = 0u32;
        for (i, &byte) in chunk.iter().enumerate() {
            word |= (byte as u32) << (8 * i);
        }
        words[1 + chunk_index] = word;
    }
}

/// 把内核消息字解码回字节载荷，返回有效长度。
fn decode(
    words: &[u32; MAX_WORDS],
    payload_bytes: usize,
    out: &mut [u8],
) -> Result<usize, OsalError> {
    let len = words[0] as usize;
    if len > payload_bytes || len > out.len() {
        // 消息头损坏（不可能由本 Adapter 写入）或调用方缓冲区被改小。
        return Err(OsalError::Internal);
    }
    for (i, slot) in out[..len].iter_mut().enumerate() {
        let word = words[1 + i / 4];
        *slot = ((word >> (8 * (i % 4))) & 0xff) as u8;
    }
    Ok(len)
}

impl IpcOps for KestrelAdapter {
    fn queue_create(&self, capacity: usize, slot_bytes: usize) -> Result<QueueHandle, OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        if capacity == 0 || slot_bytes == 0 {
            return Err(OsalError::InvalidParameter);
        }
        let cap_index = CAPACITY_TIERS
            .iter()
            .position(|&cap| cap >= capacity)
            .ok_or(OsalError::InvalidParameter)?;
        let words_index = WORD_TIERS
            .iter()
            .position(|&words| words * 4 - 4 >= slot_bytes)
            .ok_or(OsalError::InvalidParameter)?;
        let slot = cap_index * WORD_TIERS.len() + words_index;
        QUEUES
            .acquire_at(slot)
            .map(QueueHandle::from_raw)
            .ok_or(OsalError::ResourceExhausted)
    }

    fn queue_delete(&self, queue: QueueHandle) -> Result<(), OsalError> {
        // IPC_DELETE 未声明：内核队列是编译期静态对象，只能关闭、不能删除。
        let _ = queue;
        Err(OsalError::NotSupported)
    }

    fn queue_send(
        &self,
        queue: QueueHandle,
        msg: &[u8],
        timeout: Timeout,
    ) -> Result<(), OsalError> {
        let timeout = timeout.normalized();
        if in_isr() && !timeout.is_no_wait() {
            return Err(OsalError::WrongContext);
        }
        let q = resolve(queue)?;
        if q.is_closed() {
            // 关闭后发送一律 `Closed`（与内核 `try_send` 一致，这里显式化以免依赖内核细节）。
            return Err(OsalError::Closed);
        }
        if msg.len() > q.payload_bytes() {
            return Err(OsalError::InvalidParameter);
        }
        let mut words = [0u32; MAX_WORDS];
        encode(msg, &mut words);
        let kt = kernel_timeout(timeout)?;
        match q.send(&words, kt) {
            Ok(()) => Ok(()),
            Err(WaitError::Timeout) => Err(if timeout.is_no_wait() {
                OsalError::WouldBlock
            } else {
                OsalError::Timeout
            }),
            Err(WaitError::Closed) => Err(OsalError::Closed),
        }
    }

    fn queue_try_send(&self, queue: QueueHandle, msg: &[u8]) -> Result<(), OsalError> {
        let q = resolve(queue)?;
        if q.is_closed() {
            return Err(OsalError::Closed);
        }
        if msg.len() > q.payload_bytes() {
            return Err(OsalError::InvalidParameter);
        }
        let mut words = [0u32; MAX_WORDS];
        encode(msg, &mut words);
        match q.try_send(&words) {
            Ok(()) => Ok(()),
            Err(SendError::Full) => Err(OsalError::WouldBlock),
            Err(SendError::Closed) => Err(OsalError::Closed),
        }
    }

    fn queue_receive(
        &self,
        queue: QueueHandle,
        out: &mut [u8],
        timeout: Timeout,
    ) -> Result<usize, OsalError> {
        let timeout = timeout.normalized();
        if in_isr() && !timeout.is_no_wait() {
            return Err(OsalError::WrongContext);
        }
        let q = resolve(queue)?;
        if q.is_closed() {
            // OSAL 契约：`close` 之后**收发都返回 `Closed`**（不再传递消息）。内核的
            // `try_receive` 允许关闭后继续取走缓冲区里的残留消息，这里按契约拦掉，
            // 避免两个适配器中一个能"排空"、另一个不能。
            return Err(OsalError::Closed);
        }
        let payload_bytes = q.payload_bytes();
        if out.len() < payload_bytes {
            return Err(OsalError::InvalidParameter);
        }
        let mut words = [0u32; MAX_WORDS];
        let kt = kernel_timeout(timeout)?;
        match q.receive(&mut words, kt) {
            Ok(()) => decode(&words, payload_bytes, out),
            Err(WaitError::Timeout) => Err(if timeout.is_no_wait() {
                OsalError::WouldBlock
            } else {
                OsalError::Timeout
            }),
            Err(WaitError::Closed) => Err(OsalError::Closed),
        }
    }

    fn queue_try_receive(
        &self,
        queue: QueueHandle,
        out: &mut [u8],
    ) -> Result<usize, OsalError> {
        let q = resolve(queue)?;
        if q.is_closed() {
            return Err(OsalError::Closed);
        }
        let payload_bytes = q.payload_bytes();
        if out.len() < payload_bytes {
            return Err(OsalError::InvalidParameter);
        }
        let mut words = [0u32; MAX_WORDS];
        match q.try_receive(&mut words) {
            Ok(()) => decode(&words, payload_bytes, out),
            Err(RecvError::Empty) => Err(OsalError::WouldBlock),
            Err(RecvError::Closed) => Err(OsalError::Closed),
        }
    }

    fn queue_close(&self, queue: QueueHandle) -> Result<(), OsalError> {
        if in_isr() {
            return Err(OsalError::WrongContext);
        }
        let q = resolve(queue)?;
        q.close();
        Ok(())
    }

    fn queue_len(&self, queue: QueueHandle) -> Result<usize, OsalError> {
        Ok(resolve(queue)?.len())
    }

    fn queue_capacity(&self, queue: QueueHandle) -> Result<usize, OsalError> {
        Ok(resolve(queue)?.capacity())
    }

    fn queue_slot_bytes(&self, queue: QueueHandle) -> Result<usize, OsalError> {
        Ok(resolve(queue)?.payload_bytes())
    }

    fn queue_stats(&self, queue: QueueHandle) -> Result<QueueStats, OsalError> {
        let q = resolve(queue)?;
        Ok(QueueStats {
            capacity: q.capacity(),
            len: q.len(),
            sent_total: q.sent_count(),
            received_total: q.received_count(),
            full_events: q.full_events(),
            closed: q.is_closed(),
        })
    }
}
