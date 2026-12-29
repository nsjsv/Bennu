//! 开别的程序时一起交过去的：命令行的程序在哪个终端里跑，和窗口管理器给的激活令牌。

use bennu_subprocess::outside_environment;
use gio::glib;
use gio::glib::object::Cast;
use gio::prelude::AppLaunchContextExt;

use crate::terminal_emulators::TerminalChoice;

#[derive(Debug, Clone)]
pub struct LaunchContext {
    pub terminal: TerminalChoice,
    /// 新开的窗口凭它拿到焦点，已经开着的程序凭它跳到前面来。要不到是 `None`，照样开。
    pub activation_token: Option<String>,
}

impl LaunchContext {
    /// GIO 起程序时用的环境（见 [`outside_environment`]）。
    pub(crate) fn for_gio(&self) -> gio::AppLaunchContext {
        let context = TokenContext::with_token(self.activation_token.clone());
        for (name, value) in outside_environment(self.activation_token.as_deref()) {
            match value {
                Some(value) => context.setenv(name, value),
                None => context.unsetenv(name),
            }
        }
        context.upcast()
    }
}

glib::wrapper! {
    /// 经 D-Bus 起的程序（`DBusActivatable=true`）看不到环境变量：GIO 另外问启动环境要令牌，放进发给它的消息里。
    /// 绑定没有包这个虚函数，在这里接上。
    pub(crate) struct TokenContext(ObjectSubclass<token_context::TokenContext>)
        @extends gio::AppLaunchContext;
}

impl TokenContext {
    fn with_token(token: Option<String>) -> Self {
        use gio::glib::subclass::types::ObjectSubclassIsExt;

        let context: Self = glib::Object::new();
        context.imp().token.replace(token);
        context
    }
}

mod token_context {
    use std::cell::RefCell;
    use std::ffi::c_char;

    use gio::glib;
    use gio::glib::subclass::prelude::*;
    use gio::glib::translate::ToGlibPtr;

    #[derive(Default)]
    pub(crate) struct TokenContext {
        pub(super) token: RefCell<Option<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TokenContext {
        const NAME: &'static str = "BennuLaunchContext";
        type Type = super::TokenContext;
        type ParentType = gio::AppLaunchContext;
    }

    impl ObjectImpl for TokenContext {}

    // SAFETY：只填一个虚函数，签名就是绑定里声明的那个。
    unsafe impl IsSubclassable<TokenContext> for gio::AppLaunchContext {
        fn class_init(class: &mut glib::Class<Self>) {
            Self::parent_class_init::<TokenContext>(class);
            class.as_mut().get_startup_notify_id = Some(startup_notify_id);
        }
    }

    /// 交回的字由 GIO 释放。
    unsafe extern "C" fn startup_notify_id(
        context: *mut gio::ffi::GAppLaunchContext,
        _application: *mut gio::ffi::GAppInfo,
        _files: *mut glib::ffi::GList,
    ) -> *mut c_char {
        // SAFETY：这个函数只填在 `TokenContext` 的类里，来的一定是它的实例，GIO 调的时候还活着。
        let context = unsafe { &*context.cast::<<TokenContext as ObjectSubclass>::Instance>() };
        context.imp().token.borrow().to_glib_full()
    }
}
