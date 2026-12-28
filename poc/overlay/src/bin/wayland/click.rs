use super::*;
use std::sync::{Arc, Mutex};

// The default Agent panel has 20 px of padding on either side of the header.
pub(super) const EXPANDED_WIDTH: i32 = 564;
const COLLAPSED_WIDTH: i32 = 340;

#[derive(Default)]
pub(super) struct Data {
    pub rects: Vec<[i32; 4]>,
    pub commits: usize,
    pub enters: usize,
    widths: Vec<(f64, Option<i32>)>,
    panel_serials: std::collections::BTreeSet<u32>,
    background_serials: std::collections::BTreeSet<u32>,
    panel: Vec<f64>,
    background: Vec<f64>,
    background_keys: usize,
}
#[derive(Clone, Default)]
pub(super) struct Trace(Arc<Mutex<Data>>);
fn timestamp(line: &str) -> Option<f64> {
    let raw = line.strip_prefix('[')?.split_once(']')?.0.trim();
    if raw.contains(':') {
        let parts = raw.split(':').collect::<Vec<_>>();
        if parts.len() != 3 {
            return None;
        }
        Some(
            (parts[0].parse::<f64>().ok()? * 3600.
                + parts[1].parse::<f64>().ok()? * 60.
                + parts[2].parse::<f64>().ok()?)
                * 1000.,
        )
    } else {
        raw.parse().ok()
    }
}

fn press(line: &str) -> bool {
    line.contains("wl_pointer")
        && line.split_once(".button(").is_some_and(|(_, args)| {
            args.strip_suffix(')').is_some_and(|args| {
                args.split(',')
                    .next_back()
                    .is_some_and(|state| state.trim() == "1")
            })
        })
}
fn serial(line: &str) -> Option<u32> {
    line.split_once(".button(")?
        .1
        .split(',')
        .next()?
        .trim()
        .parse()
        .ok()
}
impl Trace {
    pub fn background_clicks(&self) -> usize {
        self.0.lock().unwrap().background.len()
    }
    pub fn background_keys(&self) -> usize {
        self.0.lock().unwrap().background_keys
    }
    pub fn background(&self, stderr: impl std::io::Read + Send + 'static) {
        let data = self.0.clone();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if line.contains("wl_keyboard") && line.contains(".key(") {
                    data.lock().unwrap().background_keys += 1;
                }
                if press(&line)
                    && let Some(time) = timestamp(&line)
                {
                    let mut data = data.lock().unwrap();
                    if data.background_serials.insert(serial(&line).unwrap()) {
                        data.background.push(time);
                    }
                }
            }
        });
    }
    pub fn panel(&self, stderr: impl std::io::Read + Send + 'static) -> thread::JoinHandle<()> {
        let data = self.0.clone();
        thread::spawn(move || {
            let mut width = None;
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut data = data.lock().unwrap();
                if let Some(rect) = region(&line) {
                    if rect[1] == 4 && rect[2] > 300 {
                        width = Some(rect[2]);
                    }
                    data.rects.push(rect);
                }
                if line.contains("set_input_region(") {
                    data.commits += 1;
                    // A hidden or partially revealed panel can publish no header.
                    let header = width.take();
                    if let Some(time) = timestamp(&line) {
                        data.widths.push((time, header));
                    }
                }
                if line.contains("wl_keyboard") && line.contains(".enter(") {
                    data.enters += 1;
                }
                if press(&line)
                    && let Some(time) = timestamp(&line)
                    && data.panel_serials.insert(serial(&line).unwrap())
                {
                    data.panel.push(time);
                }
            }
        })
    }
    pub fn summary(&self) -> (Vec<[i32; 4]>, usize, usize) {
        let data = self.0.lock().unwrap();
        (data.rects.clone(), data.commits, data.enters)
    }
    fn width(&self) -> Option<i32> {
        self.0
            .lock()
            .unwrap()
            .widths
            .last()
            .and_then(|(_, width)| *width)
    }
    fn expanded(&self) -> bool {
        self.width() == Some(EXPANDED_WIDTH)
    }
    #[track_caller]
    pub(super) fn wait_for_expansion(&self) {
        await_value(|| self.expanded().then_some(()));
    }
    #[track_caller]
    pub(super) fn wait_for_collapse(&self) {
        await_value(|| self.width().filter(|width| *width == COLLAPSED_WIDTH));
    }
}
fn width_at(widths: &[(f64, Option<i32>)], time: f64) -> Option<i32> {
    widths
        .iter()
        .rev()
        .find(|(when, _)| *when <= time)
        .and_then(|(_, width)| *width)
}
fn await_click_value<T>(mut observe: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = observe() {
            return value;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "click observation timeout"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
pub(super) fn exercise(trace: &Trace, offset: i64, msg: &impl Fn(&str)) {
    let move_to = |x: i64, y: i64| msg(&format!("seat seat0 cursor set {} {y}", offset + x));
    let click = |x: i64| {
        msg(&format!(
            "seat seat0 cursor set {} 20; seat seat0 cursor press button1; seat seat0 cursor release button1",
            offset + x
        ))
    };
    let mut successes = 0;
    for _ in 0..6 {
        move_to(640, 20);
        trace.wait_for_expansion();
        move_to(50, 500);
        await_click_value(|| trace.width().filter(|width| (400..530).contains(width)));
        let (panel, background) = {
            let d = trace.0.lock().unwrap();
            (d.panel.len(), d.background.len())
        };
        click(340);
        await_click_value(|| {
            let d = trace.0.lock().unwrap();
            (d.background.len() > background).then_some(())
        });
        assert_eq!(
            trace.0.lock().unwrap().panel.len(),
            panel,
            "outside press reached panel"
        );
        click(640);
        await_click_value(|| {
            let d = trace.0.lock().unwrap();
            (d.panel.len() > panel).then_some(())
        });
        let d = trace.0.lock().unwrap();
        assert_eq!(
            d.background.len(),
            background + 1,
            "center press reached background"
        );
        let inside = width_at(&d.widths, d.panel[panel]).unwrap();
        let outside = width_at(&d.widths, d.background[background]).unwrap();
        if (340..560).contains(&inside) && (340..560).contains(&outside) {
            successes += 1;
            println!(
                "sway_animation inside_recipient=panel inside_width={inside} outside_recipient=foot outside_width={outside}"
            );
        }
        drop(d);
        move_to(50, 500);
        trace.wait_for_collapse();
    }
    assert!(
        successes > 0,
        "no click was received during an intermediate input width"
    );
    let mut boundary_recipients = std::collections::BTreeSet::new();
    for range in [500..540, 400..470] {
        move_to(640, 20);
        trace.wait_for_expansion();
        move_to(50, 500);
        await_click_value(|| trace.width().filter(|width| range.contains(width)));
        let (panel, background) = {
            let d = trace.0.lock().unwrap();
            (d.panel.len(), d.background.len())
        };
        click(400);
        await_click_value(|| {
            let d = trace.0.lock().unwrap();
            (d.panel.len() > panel || d.background.len() > background).then_some(())
        });
        let d = trace.0.lock().unwrap();
        let panel_received = d.panel.len() == panel + 1;
        assert_eq!(
            usize::from(panel_received) + usize::from(d.background.len() == background + 1),
            1,
            "ambiguous click counts panel={} foot={}",
            d.panel.len() - panel,
            d.background.len() - background
        );
        let time = if panel_received {
            d.panel[panel]
        } else {
            d.background[background]
        };
        let width = width_at(&d.widths, time).unwrap();
        assert!((340..560).contains(&width));
        assert_eq!(
            panel_received,
            400 >= 640 - width / 2,
            "boundary routing disagrees with input width"
        );
        let recipient = if panel_received { "panel" } else { "foot" };
        boundary_recipients.insert(recipient);
        println!("sway_animation boundary_x=400 recipient={recipient} width={width}");
        drop(d);
        move_to(50, 500);
        trace.wait_for_collapse();
    }
    assert_eq!(
        boundary_recipients.len(),
        2,
        "moving boundary did not change recipient"
    );
    println!("sway_animation successful_intermediate_click_pairs={successes}");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expansion_waits_for_the_full_header_input_region() {
        let trace = Trace::default();
        for (width, expanded) in [(554, false), (564, true), (340, false)] {
            let log = format!(
                "[123.500] -> wl_region#9.add(40, 4, {width}, 32)\n\
                 [123.501] -> wl_surface#2.set_input_region(wl_region#9)\n"
            );
            trace.panel(std::io::Cursor::new(log)).join().unwrap();
            assert_eq!(trace.expanded(), expanded, "header width {width}");
        }
    }

    #[test]
    fn a_region_without_a_header_clears_the_previous_expansion() {
        let trace = Trace::default();
        let log = "[123.500] -> wl_region#9.add(40, 4, 564, 32)\n\
                   [123.501] -> wl_surface#2.set_input_region(wl_region#9)\n\
                   [123.502] -> wl_surface#2.set_input_region(wl_region#10)\n";
        trace.panel(std::io::Cursor::new(log)).join().unwrap();
        assert!(!trace.expanded());
    }

    #[test]
    fn duplicate_pointer_bindings_count_the_same_serial_once() {
        let trace = Trace::default();
        let log=b"[123.500] wl_pointer#8.button(17, 1, 272, 1)\n[123.501] wl_pointer#9.button(17, 1, 272, 1)\n[123.600] wl_pointer#8.button(18, 1, 272, 1)\n";
        trace
            .panel(std::io::Cursor::new(log.to_vec()))
            .join()
            .unwrap();
        assert_eq!(trace.0.lock().unwrap().panel, vec![123.5, 123.6]);
    }
    #[test]
    fn correlates_received_press_with_preceding_region() {
        assert_eq!(timestamp("[00:00:00.123500] event"), Some(123.5));
        assert!(press("[123.500] wl_pointer#8.button(3, 1, 272, 1)"));
        assert!(!press("[123.500] wl_pointer#8.button(3, 1, 272, 0)"));
        assert_eq!(
            timestamp("[123.500] wl_pointer#8.button(3, 1, 272, 1)"),
            Some(123.5)
        );
        assert_eq!(
            width_at(
                &[(120., Some(564)), (122., Some(480)), (124., Some(340))],
                123.5
            ),
            Some(480)
        );
    }
}
