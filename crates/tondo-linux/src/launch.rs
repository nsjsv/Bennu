//! 应用要开的别的程序（[`tondo::Application::launches`]）：每个编号只要一次令牌，到了只交一次（两种显示协议
//! 一样记）。

#[derive(Default)]
pub(crate) struct Launches {
    /// 要过令牌、应用还报着的编号，和令牌交了没有（交了应用还报着的也不再要：不然每处理一件事要一次）。
    asked: Vec<(u64, bool)>,
}

impl Launches {
    /// 应用现在报的里面新的（要去要令牌的）；不报了的忘掉，同一个编号再报算新的一次。
    pub(crate) fn fresh(&mut self, reported: Vec<u64>) -> Vec<u64> {
        self.asked.retain(|(id, _)| reported.contains(id));
        let fresh: Vec<u64> = reported
            .into_iter()
            .filter(|id| !self.asked.iter().any(|(asked, _)| asked == id))
            .collect();
        self.asked.extend(fresh.iter().map(|id| (*id, false)));
        fresh
    }

    /// 编号 `id` 的令牌到了：应用还在等就交（返回真）。到之前应用不要了的不交。
    pub(crate) fn answer(&mut self, id: u64) -> bool {
        match self
            .asked
            .iter_mut()
            .find(|(asked, answered)| *asked == id && !*answered)
        {
            Some((_, answered)) => {
                *answered = true;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Launches;

    #[test]
    fn each_reported_launch_gets_one_token_and_dropped_ones_get_none() {
        let mut launches = Launches::default();
        assert_eq!(launches.fresh(vec![1, 2]), [1, 2]);
        assert_eq!(launches.fresh(vec![1, 2, 3]), [3], "要过的不再要");
        assert!(launches.answer(1));
        assert!(!launches.answer(1), "同一个只交一次");
        assert_eq!(
            launches.fresh(vec![1, 2, 3]),
            Vec::<u64>::new(),
            "交了还报着也不再要"
        );
        assert_eq!(launches.fresh(vec![3]), Vec::<u64>::new());
        assert!(!launches.answer(2), "到之前不要了");
        assert_eq!(launches.fresh(vec![2, 3]), [2], "不要了又报的是新的一次");
    }
}
