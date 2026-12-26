use std::time::{Duration, Instant};

pub(super) fn intervals(times: &[Instant], start: Instant, end: Instant) -> Vec<Duration> {
    times
        .windows(2)
        .filter(|pair| start <= pair[0] && pair[1] < end)
        .map(|pair| pair[1].checked_duration_since(pair[0]).unwrap())
        .collect()
}

#[test]
fn only_pairs_inside_one_action_count() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let times = [at(0), at(5), at(8), at(12), at(305)];
    assert_eq!(
        intervals(&times, at(5), at(305)),
        [Duration::from_millis(3), Duration::from_millis(4)]
    );
}
