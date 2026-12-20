
use super::*;

#[test]
fn the_summary_reads_ordinal_total_and_whether_counting_goes_on() {
    let summary = |ordinal, total, finished| {
        summary_label(Some(SearchSummary {
            ordinal,
            total,
            finished,
        }))
    };
    assert_eq!(summary(Some(3), 17, true), "3/17");
    assert_eq!(summary(Some(3), 17, false), "3/17+");
    assert_eq!(summary(None, 17, false), "–/17+");
    assert_eq!(summary(None, 0, true), tr!("No results"));
    assert_eq!(summary(None, 0, false), tr!("Searching…"));
    assert_eq!(summary_label(None), "");
}

/// 宿主的回话决定发不发：没在打字才发，答不上来（丢了回话）不发。
#[test]
fn the_space_shortcut_passes_only_when_the_host_says_the_find_input_is_idle() {
    use futures::StreamExt;
    let outcome = |answer: Option<bool>| {
        let stream = unless_find_input_focused("close")
            .into_stream()
            .expect("有活");
        futures::executor::block_on(async move {
            let mut stream = stream;
            let mut sent = Vec::new();
            while let Some(action) = stream.next().await {
                match action {
                    crate::task::Action::Request(
                        crate::task::PreviewRequest::ReadFindInputFocus(reply),
                    ) => match answer {
                        Some(focused) => reply.send(focused).expect("还在等"),
                        None => drop(reply),
                    },
                    crate::task::Action::Request(_) => panic!("只问焦点"),
                    crate::task::Action::Output(message) => sent.push(message),
                }
            }
            sent
        })
    };
    assert_eq!(outcome(Some(false)), ["close"]);
    assert!(outcome(Some(true)).is_empty(), "在搜索框里打字");
    assert!(outcome(None).is_empty(), "答不上来就不关");
}
