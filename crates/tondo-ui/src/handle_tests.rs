//! 后台线程交回改动（[`crate::Handle`]）：按交的先后做、一轮只重新描述一次，连着交只叫醒一次，平台
//! 给叫醒办法之前交的给的时候马上叫醒；后台分批交回 10 万行，列表跟着变长。每一帧照样核对两条不变量
//! （见 [`super::harness`]）。

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tondo::Application;

use super::harness::Harness;
use crate::{list, text, App, Element, Handle, WindowId};

#[derive(Default)]
struct Loader {
    handle: Option<Handle<Loader>>,
    rows: usize,
    log: Vec<u32>,
    /// 重新描述了几次。
    views: Cell<usize>,
}

impl App for Loader {
    fn view(&self, _window: WindowId) -> Element<Self> {
        self.views.set(self.views.get() + 1);
        list(self.rows, 20.0, |_: &Loader, index| {
            text(format!("第 {index} 行")).into()
        })
        .into()
    }

    fn started(&mut self, handle: Handle<Self>) {
        self.handle = Some(handle);
    }
}

fn loader() -> (Harness<Loader>, Handle<Loader>, Arc<AtomicUsize>) {
    let mut harness = Harness::new(Loader::default(), 300, 200);
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&woken);
    harness.runtime.set_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    harness.settle();
    let handle = harness
        .runtime
        .app()
        .handle
        .clone()
        .expect("开始跑时给了句柄");
    (harness, handle, woken)
}

#[test]
fn changes_from_other_threads_apply_in_order_with_one_wakeup_and_one_rebuild() {
    let (mut harness, handle, woken) = loader();
    let views = harness.runtime.app().views.get();
    let worker = thread::spawn(move || {
        for step in 0..5 {
            handle.update(move |app: &mut Loader| app.log.push(step));
        }
    });
    worker.join().expect("后台线程跑完");
    assert_eq!(woken.load(Ordering::SeqCst), 1, "连着交的五件只叫醒一次");
    harness.woken();
    harness.settle();
    let app = harness.runtime.app();
    assert_eq!(app.log, [0, 1, 2, 3, 4], "按交的先后做");
    assert_eq!(app.views.get(), views + 1, "五件做完只重新描述一次");
    // 做完了再交：又叫醒一次。
    app.handle
        .clone()
        .expect("句柄")
        .update(|app: &mut Loader| app.log.push(9));
    assert_eq!(woken.load(Ordering::SeqCst), 2);
}

#[test]
fn changes_handed_in_before_the_platform_is_ready_wake_it_when_it_is() {
    let mut harness = Harness::new(Loader::default(), 300, 200);
    let handle = harness.runtime.app().handle.clone().expect("句柄");
    handle.update(|app: &mut Loader| app.rows = 3);
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&woken);
    harness.runtime.set_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    assert_eq!(
        woken.load(Ordering::SeqCst),
        1,
        "给叫醒办法时队列不空，马上叫醒"
    );
    harness.woken();
    harness.settle();
    assert_eq!(harness.runtime.app().rows, 3);
}

/// 后台交回一大串、每件都不快：做一轮就让出来画一帧、接按键，剩下的叫醒以后接着做，先后不乱。
#[test]
fn a_long_queue_lets_frames_and_keys_in_between() {
    let (mut harness, handle, woken) = loader();
    for step in 0..10 {
        handle.update(move |app: &mut Loader| {
            thread::sleep(Duration::from_millis(2));
            app.log.push(step);
        });
    }
    let mut turns = 0;
    while harness.runtime.app().log.len() < 10 {
        turns += 1;
        assert_eq!(woken.load(Ordering::SeqCst), turns, "没做完的再叫醒一次");
        harness.woken();
        harness.frame();
    }
    assert!(turns >= 5, "一轮最多两件：{turns}");
    assert_eq!(woken.load(Ordering::SeqCst), turns, "做完了不再叫");
    assert_eq!(harness.runtime.app().log, Vec::from_iter(0..10));
}

#[test]
fn a_huge_folder_handed_back_in_batches_grows_the_list_batch_by_batch() {
    let (mut harness, handle, _) = loader();
    let worker = thread::spawn(move || {
        for _ in 0..50 {
            handle.update(|app: &mut Loader| app.rows += 2000);
        }
    });
    worker.join().expect("后台线程跑完");
    harness.woken();
    harness.frame();
    assert_eq!(harness.runtime.app().rows, 100_000);
    // 读着的时候滚下去：只生成看得见的，照样逐帧核对。
    harness.wheel(100.0, 100.0, 30.0);
    harness.settle();
    assert!(!harness.wants_frame());
}
