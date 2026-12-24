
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

