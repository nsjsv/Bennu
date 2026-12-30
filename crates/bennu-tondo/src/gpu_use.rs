//! 设置里的「显卡加速」：窗口什么时候用显卡画。主窗口和文件选择门户同一条规则。

use tondo_ui::Rendering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuUse {
    /// 大片在动时才用，停下来放开。
    #[default]
    Smart,
    Always,
    Off,
}

impl GpuUse {
    pub const ALL: [Self; 3] = [Self::Smart, Self::Always, Self::Off];

    pub const fn config_value(self) -> &'static str {
        match self {
            Self::Smart => "smart",
            Self::Always => "always",
            Self::Off => "off",
        }
    }

    /// `chosen` 是存着的值，`None` 是还没选过：以前只有开和关，打开过的（`turned_on`）一直用显卡，没打开过的
    /// 分不出是不要还是没管过，用智能。不认识的值是 `None`。
    pub fn from_stored(chosen: Option<&str>, turned_on: bool) -> Option<Self> {
        match (chosen, turned_on) {
            (Some(value), _) => Self::ALL
                .into_iter()
                .find(|choice| choice.config_value() == value),
            (None, true) => Some(Self::Always),
            (None, false) => Some(Self::Smart),
        }
    }

    /// `gpu_works`：启动时在显卡上真画出过一帧。没画出来的一直用 CPU。
    pub fn rendering(self, gpu_works: bool) -> Rendering {
        match (gpu_works, self) {
            (false, _) | (true, Self::Off) => Rendering::Cpu,
            (true, Self::Smart) => Rendering::Auto,
            (true, Self::Always) => Rendering::Gpu,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_had_turned_the_gpu_on_keeps_it_on_and_everyone_else_gets_smart() {
        assert_eq!(GpuUse::from_stored(None, true), Some(GpuUse::Always));
        assert_eq!(GpuUse::from_stored(None, false), Some(GpuUse::Smart));
        // 选过以后只看选的，以前的开关不再算。
        for choice in GpuUse::ALL {
            for turned_on in [true, false] {
                assert_eq!(
                    GpuUse::from_stored(Some(choice.config_value()), turned_on),
                    Some(choice)
                );
            }
        }
        assert_eq!(GpuUse::from_stored(Some("sometimes"), true), None);
    }
}
