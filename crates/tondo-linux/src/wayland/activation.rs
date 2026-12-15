//! 把窗口提到前面、给它焦点（xdg-activation-v1）。合成器凭启动方给的令牌放行：程序自己启动时的令牌在环境变量
//! `XDG_ACTIVATION_TOKEN` 里，用在第一个窗口上；再开一次程序时，主实例从转来的请求里拿到令牌，应用放进
//! [`tondo::Window::activation`]。没有令牌的自己要一个，合成器多半只让它闪一下（防抢焦点）。
//!
//! 开别的程序（[`tondo::Application::launches`]）时也向合成器要令牌，交给应用放进新程序的环境。

use smithay_client_toolkit::activation::{
    ActivationHandler, ActivationState, RequestData, RequestDataExt,
};
use smithay_client_toolkit::delegate_activation;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::QueueHandle;

use super::window::Client;

pub(crate) fn bind_activation(
    globals: &GlobalList,
    queue: &QueueHandle<Client>,
) -> Option<ActivationState> {
    ActivationState::bind(globals, queue).ok()
}

/// 程序自己启动时拿到的令牌。只用一次：交给子进程的环境里留着也没用，合成器不会认第二次。
pub(crate) fn startup_token() -> Option<String> {
    std::env::var("XDG_ACTIVATION_TOKEN")
        .ok()
        .filter(|token| !token.is_empty())
}

/// 向合成器要的一个令牌，和要来做什么。
pub(crate) struct TokenRequest {
    /// 带着最近一次输入和拿着键盘的面：合成器凭这两样认出是用户刚要的。
    data: RequestData,
    purpose: TokenPurpose,
}

enum TokenPurpose {
    /// 把这个面的窗口提到前面。
    Activate(WlSurface),
    /// 给要开的别的程序（[`tondo::Application::launches`] 的编号）。
    Launch(u64),
}

impl RequestDataExt for TokenRequest {
    fn app_id(&self) -> Option<&str> {
        self.data.app_id()
    }

    fn seat_and_serial(&self) -> Option<(&WlSeat, u32)> {
        self.data.seat_and_serial()
    }

    fn surface(&self) -> Option<&WlSurface> {
        self.data.surface()
    }
}

impl Client {
    /// 窗口 `index` 要的这一次「提到前面」还没做的话做掉（建窗口、应用换了新的一次时）。
    pub(crate) fn sync_activation(&mut self, index: usize) {
        let top = &mut self.windows[index];
        let wanted = top.spec.activation.clone();
        if wanted.is_none() || top.activated == wanted {
            return;
        }
        top.activated = wanted.clone();
        let token = wanted.and_then(|activation| activation.token().map(str::to_owned));
        let surface = self.windows[index].surface().clone();
        self.activate(&surface, token);
    }

    /// 有令牌直接用，没有的向合成器要一个，到了再用（[`ActivationHandler::new_token`]）。
    pub(crate) fn activate(&self, surface: &WlSurface, token: Option<String>) {
        let Some(activation) = &self.activation else {
            return;
        };
        match token {
            Some(token) => activation.activate::<Client>(surface, token),
            // 拿着键盘的是自己的另一个窗口（点了被模态窗口挡着的父窗口）时凭它要；没有的凭要提的这个。
            None => activation.request_token_with_data::<Client, _>(
                &self.queue,
                TokenRequest {
                    data: self.activation_request(
                        Some(self.app_id.clone()),
                        self.keyboard_surface().or_else(|| Some(surface.clone())),
                    ),
                    purpose: TokenPurpose::Activate(surface.clone()),
                },
            ),
        }
    }

    /// 应用新报的要开的程序各要一个令牌；合成器不支持的马上交「没有」。
    pub(crate) fn sync_launches(&mut self) {
        for id in self.launches.fresh(self.app.launches()) {
            let Some(activation) = &self.activation else {
                self.loop_handle
                    .insert_idle(move |client| client.launch_token(id, None));
                continue;
            };
            activation.request_token_with_data::<Client, _>(
                &self.queue,
                TokenRequest {
                    data: self.activation_request(None, self.keyboard_surface()),
                    purpose: TokenPurpose::Launch(id),
                },
            );
        }
    }

    fn keyboard_surface(&self) -> Option<WlSurface> {
        let index = self.index_of(self.keyboard_window?)?;
        Some(self.windows[index].surface().clone())
    }

    fn activation_request(
        &self,
        app_id: Option<String>,
        surface: Option<WlSurface>,
    ) -> RequestData {
        RequestData {
            app_id,
            seat_and_serial: self
                .seats
                .seats()
                .next()
                .map(|seat| (seat, self.transfers.serial)),
            surface,
        }
    }

    fn launch_token(&mut self, id: u64, token: Option<String>) {
        if self.launches.answer(id) {
            self.app.launch_token(id, token);
            self.after_event();
        }
    }
}

impl ActivationHandler for Client {
    type RequestData = TokenRequest;

    fn new_token(&mut self, token: String, request: &TokenRequest) {
        match (&request.purpose, &self.activation) {
            (TokenPurpose::Launch(id), _) => self.launch_token(*id, Some(token)),
            (TokenPurpose::Activate(surface), Some(activation)) => {
                activation.activate::<Client>(surface, token);
            }
            (TokenPurpose::Activate(_), None) => {}
        }
    }
}

delegate_activation!(Client, TokenRequest);
