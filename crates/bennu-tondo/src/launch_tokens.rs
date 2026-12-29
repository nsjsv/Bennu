//! 开别的程序之前先向窗口管理器要一个激活令牌：新窗口凭它拿到焦点，已经开着的程序（浏览器、编辑器）凭它跳到前面来。

use std::collections::BTreeMap;
use std::future::Future;

use futures::channel::oneshot;
use tondo_ui::Task;

/// 要到的令牌交给它；窗口管理器不给的是 `None`。
pub type TokenReply = oneshot::Sender<Option<String>>;

/// 等着令牌的，外壳各留一份：框架按编号去要（[`tondo_ui::App::launches`]）、交回来（[`tondo_ui::App::launch_token`]）。
#[derive(Default)]
pub struct LaunchTokens {
    last: u64,
    waiting: BTreeMap<u64, TokenReply>,
}

impl LaunchTokens {
    pub fn ask(&mut self, reply: TokenReply) {
        self.last += 1;
        self.waiting.insert(self.last, reply);
    }

    pub fn waiting(&self) -> Vec<u64> {
        self.waiting.keys().copied().collect()
    }

    pub fn arrived(&mut self, id: u64, token: Option<String>) {
        let reply = self.waiting.remove(&id).expect("框架只交要过的，各一次");
        // 等的那件活已经被丢掉时没人收。
        let _ = reply.send(token);
    }
}

/// 要到令牌再跑 `launch`；外壳丢了回话（在退出）时没有令牌，照样开。`request` 是外壳要令牌的那种请求。
pub fn launching<T, R, A, F>(
    request: impl FnOnce(TokenReply) -> R,
    launch: impl FnOnce(Option<String>) -> F + Send + 'static,
    finished: impl FnOnce(A) -> T + Send + 'static,
) -> Task<T, R>
where
    T: Send + 'static,
    R: Send + 'static,
    A: Send + 'static,
    F: Future<Output = A> + Send + 'static,
{
    let (reply, token) = oneshot::channel();
    let started = async move { launch(token.await.ok().flatten()).await };
    Task::request(request(reply)).chain(Task::perform(started, finished))
}

#[cfg(test)]
mod tests {
    use futures::{executor::block_on, StreamExt};
    use tondo_ui::task::Action;

    use super::*;

    /// 程序等令牌到了才开，拿到的是自己要的那个；要不到、外壳不答都照样开。
    #[test]
    fn a_program_starts_once_its_token_is_here_or_known_not_to_come() {
        let mut tokens = LaunchTokens::default();
        let mut starting = [(), ()].map(|()| {
            let started = launching(|reply| reply, |token| async { token }, |token| token);
            started.into_stream().expect("有活")
        });
        for stream in &mut starting {
            let Some(Action::Request(reply)) = block_on(stream.next()) else {
                panic!("先要令牌");
            };
            tokens.ask(reply);
        }
        let ids = tokens.waiting();
        tokens.arrived(ids[1], Some("second".to_owned()));
        assert_eq!(tokens.waiting(), ids[..1], "交过的不再要");
        drop(tokens);

        let started = starting.map(|mut stream| match block_on(stream.next()) {
            Some(Action::Output(token)) => token,
            _ => panic!("开了"),
        });
        assert_eq!(started, [None, Some("second".to_owned())]);
    }
}
