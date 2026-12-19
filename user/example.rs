//! 示例应用任务（`user/` 目录自带的演示，可直接改成你自己的任务或整个删掉）。
//!
//! - [`producer`]（优先级 3）：每 200 ms 向 `APP_QUEUE` 投递 `[序号, 发送时 tick]`；
//! - [`consumer`]（优先级 2）：阻塞接收并打印（慢速串口不会拖住生产者）；
//! - [`heartbeat`]（优先级 1）：每 500 ms 打印一次节拍/任务数/当前任务状态。

use crate::kernel::ipc::{Queue, Timeout};
use crate::tasks::*;

/// 应用自己的 IPC 队列：容量 4 条消息，每条 2 个字（`[序号, 节拍]`）。
static APP_QUEUE: Queue<4, 2> = Queue::new();

/// 生产者任务：`param` = 起始序号。
extern "C" fn producer(param: *mut u8) -> ! {
    let mut seq = param as u32;
    loop {
        let tick = ticks();
        // 非阻塞投递：队列满时丢弃（由队列计数），不拖住实时任务。
        let _ = APP_QUEUE.try_send(&[seq, tick]);
        seq = seq.wrapping_add(1);
        delay_ms(200);
    }
}

/// 消费者任务：`param` = 名字（一个静态字节串的地址，演示 `void*` 风格参数）。
extern "C" fn consumer(param: *mut u8) -> ! {
    let name = param as usize;
    let mut msg = [0u32; 2];
    loop {
        if APP_QUEUE.receive(&mut msg, Timeout::Forever).is_ok() {
            crate::kprintln!(
                "[consumer@{}] msg seq={} sent_at_tick={} (name ptr={:#x})",
                ticks(),
                msg[0],
                msg[1],
                name
            );
        }
    }
}

/// 心跳任务：每 500 ms 报告一次。
extern "C" fn heartbeat(param: *mut u8) -> ! {
    let id = param as u32;
    loop {
        crate::kprintln!(
            "[heartbeat] id={} tick={} hz={} tasks={} state={}",
            id,
            ticks(),
            tick_hz(),
            task_count(),
            current_state_tag()
        );
        delay_ms(500);
    }
}

/// 创建示例的三个任务；返回是否全部创建成功。
pub fn start() -> bool {
    // 对应 xTaskCreate(producer, "producer", 1024, (void*)1000, 3, NULL)
    let ok_prod = task_create(producer, "producer", 1024, 1000usize as *mut u8, 3);
    let name_ptr = b"consumer".as_ptr() as *mut u8;
    let ok_cons = task_create(consumer, "consumer", 1024, name_ptr, 2);
    let ok_hb = task_create(heartbeat, "heartbeat", 1024, 1usize as *mut u8, 1);
    crate::kprintln!(
        "示例任务创建结果: producer={} consumer={} heartbeat={}；已注册 {} 个任务（start_scheduler 会自动补 idle）",
        ok_prod,
        ok_cons,
        ok_hb,
        task_count()
    );
    ok_prod && ok_cons && ok_hb
}
