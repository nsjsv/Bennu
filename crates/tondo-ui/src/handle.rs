//! 带到别的线程去的句柄：后台活（读目录、缩略图、搜索、复制进度、文件变动）干完了，把「怎么改应用
//! 状态」交回界面线程、叫醒界面。和框架别的地方一样没有消息类型，交的就是改状态的闭包。
//!
//! 不带异步运行时：应用用 tokio 的，tokio 任务里干完调 [`Handle::update`]；用线程的开线程。框架不替应用
//! 挑执行器，也就不会和应用自己的运行时打架。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tondo::Waker;

type Change<S> = Box<dyn FnOnce(&mut S) + Send>;

/// 醒来一次最多做这么久，剩下的让出去再接着做：后台一口气交回几百件时，中间照样画得出一帧、接得住按键。
const TURN: Duration = Duration::from_millis(4);

/// 见模块说明。能克隆、能带到任何线程（和 `S` 本身能不能跨线程无关：交过来的闭包在界面线程上跑）。
pub struct Handle<S> {
    inner: Arc<Inner<S>>,
}

struct Inner<S> {
    queue: Mutex<VecDeque<Change<S>>>,
    /// 平台给的叫醒办法：句柄比平台先有，给之前交的先排着。
    waker: OnceLock<Waker>,
}

impl<S> Clone for Handle<S> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<S: 'static> Handle<S> {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                queue: Mutex::new(VecDeque::new()),
                waker: OnceLock::new(),
            }),
        }
    }

    /// 交一件要在界面线程上做的事（改应用状态）。哪个线程都能调；界面醒来以后按交的先后做，一次醒来做的
    /// 只重新描述一次：一批交回很多件也不会每件重排一次。
    pub fn update(&self, change: impl FnOnce(&mut S) + Send + 'static) {
        let first = {
            let mut queue = self.lock();
            queue.push_back(Box::new(change));
            queue.len() == 1
        };
        // 队列原来不空的话已经叫过了，界面醒来会一起做完。
        if first {
            self.wake();
        }
    }

    /// 平台给了叫醒的办法：之前就交了的马上叫醒。
    pub(crate) fn set_waker(&self, waker: Waker) {
        let waker = self.inner.waker.get_or_init(|| waker);
        if !self.lock().is_empty() {
            waker();
        }
    }

    fn wake(&self) {
        if let Some(waker) = self.inner.waker.get() {
            waker();
        }
    }

    /// 界面线程上：交来的按先后做一轮（[`TURN`]），没做完的再叫醒一次。做了没有？
    pub(crate) fn run(&self, state: &mut S) -> bool {
        let started = Instant::now();
        let mut changed = false;
        while let Some(change) = self.next() {
            change(state);
            changed = true;
            if started.elapsed() >= TURN {
                if !self.lock().is_empty() {
                    self.wake();
                }
                break;
            }
        }
        changed
    }

    /// 单独一步，拿出来锁就放开：改的时候可能又交一件进来。
    fn next(&self) -> Option<Change<S>> {
        self.lock().pop_front()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Change<S>>> {
        self.inner
            .queue
            .lock()
            .expect("锁里只放进、拿出（交来的闭包在界面线程上才跑），拿着锁时不会出错")
    }
}
