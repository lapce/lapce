use std::{
    collections::HashMap,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};

/// A program can empty a file and then write it, or write it in parts. Its reports come closer
/// together than this.
const QUIET: Duration = Duration::from_millis(50);

/// A file that is written all the time, such as a log, is passed on this long after its first
/// report.
const LATEST: Duration = Duration::from_millis(500);

/// Starts a thread that passes each path sent to it to `pass_on`, once its reports have ended.
/// The thread ends when every sender is dropped.
pub fn when_quiet(pass_on: impl Fn(PathBuf) + Send + 'static) -> Sender<PathBuf> {
    let (sender, receiver) = unbounded();
    thread::spawn(move || {
        let mut reports = Reports::default();
        loop {
            let received = match reports.next_due() {
                Some(due) => receiver.recv_deadline(due),
                None => receiver.recv().map_err(RecvTimeoutError::from),
            };
            match received {
                Ok(path) => reports.add(path, Instant::now()),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            reports
                .take_due(Instant::now())
                .into_iter()
                .for_each(&pass_on);
        }
    });
    sender
}

#[derive(Default)]
struct Reports {
    /// When each path was first and last reported.
    waiting: HashMap<PathBuf, (Instant, Instant)>,
}

impl Reports {
    fn add(&mut self, path: PathBuf, now: Instant) {
        self.waiting.entry(path).or_insert((now, now)).1 = now;
    }

    fn next_due(&self) -> Option<Instant> {
        self.waiting.values().map(due).min()
    }

    fn take_due(&mut self, now: Instant) -> Vec<PathBuf> {
        let mut taken = Vec::new();
        self.waiting.retain(|path, times| {
            let waits = due(times) > now;
            if !waits {
                taken.push(path.clone());
            }
            waits
        });
        taken
    }
}

fn due((first, last): &(Instant, Instant)) -> Instant {
    (*last + QUIET).min(*first + LATEST)
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    use super::Reports;

    /// When each path is passed on, for reports of (path, milliseconds from the start), looked
    /// at every 10 ms.
    fn passed_on(reported: &[(&str, u64)]) -> Vec<(String, u64)> {
        let start = Instant::now();
        let mut reports = Reports::default();
        let mut passed = Vec::new();
        for ms in (0..1500).step_by(10) {
            let now = start + Duration::from_millis(ms);
            for (path, _) in reported.iter().filter(|(_, at)| *at == ms) {
                reports.add(PathBuf::from(path), now);
            }
            for path in reports.take_due(now) {
                passed.push((path.to_str().unwrap().to_string(), ms));
            }
        }
        assert_eq!(reports.next_due(), None, "nothing waits at the end");
        passed
    }

    #[test]
    fn a_path_is_passed_on_once_its_reports_have_ended() {
        assert_eq!(
            passed_on(&[("a", 0), ("a", 40), ("b", 60), ("a", 80), ("a", 300)]),
            [
                ("b".to_string(), 110),
                ("a".to_string(), 130),
                ("a".to_string(), 350)
            ]
        );
    }

    #[test]
    fn a_path_that_is_reported_all_the_time_is_passed_on_every_half_second() {
        let reported: Vec<_> = (0..120).map(|n| ("log", n * 10)).collect();
        assert_eq!(
            passed_on(&reported),
            [
                ("log".to_string(), 500),
                ("log".to_string(), 1010),
                ("log".to_string(), 1240)
            ]
        );
    }
}
