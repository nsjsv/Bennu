//! 会话总线上的事（系统设置门户、托盘）在界面线程的事件循环上跑：calloop 的异步执行器推 zbus 的连接（连接自己的
//! 执行器 `internal_executor(false)`，也排在这个执行器上），不另开线程；空闲时不醒，套接字有数据才被 async-io 叫醒。
//! D-Bus 那边来的（设置变了、托盘被点了）经通道交回事件循环。和读屏适配器同一个 zbus、同一套 async-io。

use std::future::Future;

use calloop::channel::{self, Sender};
use calloop::futures::Scheduler;
use calloop::LoopHandle;
use futures_lite::future;
use tondo::{Application, SystemSettings, TrayEvent};

/// D-Bus 那边交回事件循环的。
pub(crate) enum FromBus {
    Settings(SystemSettings),
    Tray(TrayEvent),
}

impl FromBus {
    /// 交给应用。
    pub(crate) fn deliver(self, app: &mut dyn Application) {
        match self {
            Self::Settings(settings) => app.system_settings(settings),
            Self::Tray(event) => app.tray_event(event),
        }
    }
}

/// 往事件循环上排 D-Bus 的活、往回交东西的。
pub(crate) struct Bus {
    pub(crate) scheduler: Scheduler<()>,
    pub(crate) sender: Sender<FromBus>,
}

/// 在 `handle` 的事件循环上开始：交回来的调 `deliver`；接着读系统设置、跟着变。
pub(crate) fn start<D: 'static>(
    handle: &LoopHandle<'static, D>,
    mut deliver: impl FnMut(&mut D, FromBus) + 'static,
) -> Result<Bus, calloop::Error> {
    let (sender, incoming) = channel::channel();
    handle
        .insert_source(incoming, move |event, _, data| {
            if let channel::Event::Msg(message) = event {
                deliver(data, message);
            }
        })
        .map_err(|error| error.error)?;
    let (executor, scheduler) = calloop::futures::executor::<()>()?;
    handle
        .insert_source(executor, |(), _, _| {})
        .map_err(|error| error.error)?;
    let bus = Bus { scheduler, sender };
    crate::settings::watch(&bus);
    Ok(bus)
}

impl Bus {
    /// 排一件事；事件循环还在就排得上（执行器和它一起收）。
    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + 'static) {
        let _ = self.scheduler.schedule(task);
    }

    /// 连上会话总线（`builder` 里要了名字的一并要上）：连接自己的执行器排在这个事件循环上推，一直推到连接关掉
    /// （[`zbus::Connection::close`]）。不能早停：收尾时撤销（门户的 `Close`）、关连接本身都要它推着。
    pub(crate) fn connect(
        &self,
        builder: zbus::connection::Builder<'static>,
    ) -> impl Future<Output = zbus::Result<zbus::Connection>> + 'static {
        let scheduler = self.scheduler.clone();
        async move {
            let connection = builder.internal_executor(false).build().await?;
            // 拿着连接推到它关掉：用连接的（托盘、不让黑屏）收掉时自己关。
            let ticking = connection.clone();
            let ticks = async move {
                let closed = ticking.clone();
                future::or(
                    async {
                        loop {
                            ticking.executor().tick().await;
                        }
                    },
                    closed.closed(),
                )
                .await;
            };
            let _ = scheduler.schedule(ticks);
            Ok(connection)
        }
    }
}
