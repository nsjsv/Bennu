//! 按键：按的是哪个键、按出来什么字、按着哪些修饰键。

use bitflags::bitflags;

pub use key::Key;

pub mod key {
    use smol_str::SmolStr;

    /// 一个键：有名字的（方向键、回车、F1……）、按出来的字，或者认不出的。
    #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum Key<C = SmolStr> {
        Named(Named),
        Character(C),
        Unidentified,
    }

    impl Key {
        /// 借着看：字是 `&str`，好拿来和字面量比。
        pub fn as_ref(&self) -> Key<&str> {
            match self {
                Self::Named(named) => Key::Named(*named),
                Self::Character(text) => Key::Character(text.as_str()),
                Self::Unidentified => Key::Unidentified,
            }
        }
    }

    /// 有名字的键：Bennu 用得到的这些。
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum Named {
        ArrowDown,
        ArrowLeft,
        ArrowRight,
        ArrowUp,
        Backspace,
        ContextMenu,
        Copy,
        Cut,
        Delete,
        End,
        Enter,
        Escape,
        F1,
        F2,
        F3,
        F4,
        F5,
        F6,
        F7,
        F8,
        F9,
        F10,
        F11,
        F12,
        Home,
        Insert,
        PageDown,
        PageUp,
        Paste,
        Space,
        Tab,
    }
}

bitflags! {
    /// 按着的修饰键。
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
    pub struct Modifiers: u32 {
        const SHIFT = 1;
        const CTRL = 1 << 1;
        const ALT = 1 << 2;
        /// Super（Windows 徽标键）。
        const LOGO = 1 << 3;
    }
}

impl Modifiers {
    /// 快捷键的主修饰键：Linux 上是 Ctrl。
    pub const COMMAND: Self = Self::CTRL;

    pub fn shift(self) -> bool {
        self.contains(Self::SHIFT)
    }

    pub fn control(self) -> bool {
        self.contains(Self::CTRL)
    }

    pub fn alt(self) -> bool {
        self.contains(Self::ALT)
    }

    pub fn logo(self) -> bool {
        self.contains(Self::LOGO)
    }

    pub fn command(self) -> bool {
        self.contains(Self::COMMAND)
    }
}
