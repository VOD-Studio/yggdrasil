//! Markdown 渲染专用的常驻工作线程池。
//!
//! 用于并行渲染同一篇文档内多个未缓存的 KaTeX 公式或 Mermaid 图表。
//! 调用线程自身也会参与消费任务队列（caller-participating），因此：
//! - 即使在嵌套或高并发调用下也不会死锁；
//! - 工作线程常驻，可复用各线程上的 `thread_local! KATEX_CTX`；
//! - 单项任务零锁开销，直接在当前线程执行。

use std::any::Any;
use std::collections::VecDeque;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::thread;

type Task = Box<dyn FnOnce() + Send + 'static>;

struct Pool {
    worker_count: usize,
    state: Arc<(Mutex<VecDeque<Task>>, Condvar)>,
}

impl Pool {
    fn new() -> Self {
        let parallelism = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        // 调用线程本身参与执行，因此只需额外派生 parallelism - 1 个工作线程，
        // 上限 7 个以控制高核数机器上的线程局部内存占用。
        let worker_count = parallelism.saturating_sub(1).clamp(1, 7);
        let state = Arc::new((Mutex::new(VecDeque::<Task>::new()), Condvar::new()));

        for idx in 0..worker_count {
            let state = Arc::clone(&state);
            let _ = thread::Builder::new()
                .name(format!("ygg-md-{idx}"))
                .spawn(move || loop {
                    let task = {
                        let (lock, cv) = &*state;
                        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if let Some(task) = queue.pop_front() {
                                break task;
                            }
                            queue = cv.wait(queue).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    task();
                });
        }

        Self {
            worker_count,
            state,
        }
    }
}

static POOL: LazyLock<Pool> = LazyLock::new(Pool::new);

struct Batch<T, R, F> {
    inputs: Mutex<Vec<(usize, T)>>,
    results: Mutex<Vec<Option<R>>>,
    remaining: AtomicUsize,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
    done_lock: Mutex<()>,
    done_cv: Condvar,
    f: F,
}

impl<T, R, F> Batch<T, R, F>
where
    T: Send + 'static,
    R: Send + 'static,
    F: Fn(T) -> R + Send + Sync + 'static,
{
    fn run(&self) {
        loop {
            let item = {
                let mut inputs = self.inputs.lock().unwrap_or_else(|e| e.into_inner());
                inputs.pop()
            };
            let Some((idx, input)) = item else {
                break;
            };
            match catch_unwind(AssertUnwindSafe(|| (self.f)(input))) {
                Ok(res) => {
                    let mut results = self.results.lock().unwrap_or_else(|e| e.into_inner());
                    results[idx] = Some(res);
                }
                Err(payload) => {
                    let mut slot = self.panic.lock().unwrap_or_else(|e| e.into_inner());
                    if slot.is_none() {
                        *slot = Some(payload);
                    }
                }
            }
            if self.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                let _guard = self.done_lock.lock().unwrap_or_else(|e| e.into_inner());
                self.done_cv.notify_one();
            }
        }
    }
}

/// 将 `items` 按顺序映射为 `Vec<R>`；多项时在常驻线程池与当前线程间并行执行。
pub(crate) fn par_map<T, R, F>(items: Vec<T>, f: F) -> Vec<R>
where
    T: Send + 'static,
    R: Send + 'static,
    F: Fn(T) -> R + Send + Sync + 'static,
{
    let len = items.len();
    if len <= 1 {
        return items.into_iter().map(f).collect();
    }

    let pool = &*POOL;
    let mut indexed: Vec<(usize, T)> = items.into_iter().enumerate().collect();
    indexed.reverse();
    let mut results = Vec::with_capacity(len);
    results.resize_with(len, || None);

    let batch = Arc::new(Batch {
        inputs: Mutex::new(indexed),
        results: Mutex::new(results),
        remaining: AtomicUsize::new(len),
        panic: Mutex::new(None),
        done_lock: Mutex::new(()),
        done_cv: Condvar::new(),
        f,
    });

    let wake = (len - 1).min(pool.worker_count);
    {
        let (lock, cv) = &*pool.state;
        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..wake {
            let batch_ref = Arc::clone(&batch);
            queue.push_back(Box::new(move || batch_ref.run()));
        }
        if wake == 1 {
            cv.notify_one();
        } else {
            cv.notify_all();
        }
    }

    // 调用线程参与消费，避免全部工作线程忙碌时饥饿或死锁。
    batch.run();

    if batch.remaining.load(Ordering::Acquire) > 0 {
        let mut guard = batch.done_lock.lock().unwrap_or_else(|e| e.into_inner());
        while batch.remaining.load(Ordering::Acquire) > 0 {
            guard = batch.done_cv.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    if let Some(payload) = batch.panic.lock().unwrap_or_else(|e| e.into_inner()).take() {
        resume_unwind(payload);
    }

    let mut results = batch.results.lock().unwrap_or_else(|e| e.into_inner());
    results
        .drain(..)
        .map(|slot| slot.expect("并行批次的所有任务结果应已写入"))
        .collect()
}
