use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const FIRST_RETRY_DELAY: Duration = Duration::from_millis(500);
pub const MAX_RETRY_DELAY: Duration = Duration::from_secs(5);
/// これより短い時間で途切れた接続は、つながらなかったものとみなして待ち時間を延ばし続ける。
const STABLE_UPTIME: Duration = Duration::from_secs(5);

/// 音声出力につながっているかどうか。接続を保つスレッドが書き、GUIと監視スレッドが読む。
#[derive(Debug, Default)]
pub struct LinkStatus {
    connected: AtomicBool,
    error: Mutex<Option<String>>,
}

impl LinkStatus {
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn error_message(&self) -> Option<String> {
        self.error.lock().ok().and_then(|guard| guard.clone())
    }

    fn set_connected(&self) {
        self.set_error(None);
        self.connected.store(true, Ordering::Relaxed);
    }

    fn set_disconnected(&self, error: &str) {
        self.connected.store(false, Ordering::Relaxed);
        self.set_error(Some(format!(
            "{error}。自動で再接続を試みています（音声出力デバイスの接続を確認してください）"
        )));
    }

    fn set_error(&self, message: Option<String>) {
        if let Ok(mut guard) = self.error.lock() {
            *guard = message;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkEvent {
    /// `generation`番目に開いたストリームが使えなくなった。
    Failed {
        generation: u64,
        message: String,
    },
    TimedOut,
    Stop,
}

/// 音声出力を開く処理と、待つ処理。テストでは実際のデバイスと時計の代わりを渡す。
pub trait LinkBackend {
    type Stream;

    fn open(&mut self, generation: u64) -> Result<Self::Stream, String>;
    /// 次の出来事を待つ。`timeout`が`None`のときは、起きるまで待つ。
    fn wait(&mut self, timeout: Option<Duration>) -> LinkEvent;
    /// 任意の時点からの経過時間。
    fn now(&self) -> Duration;
}

/// `LinkEvent::Stop`を受け取るまで音声出力につなぎ続け、途切れたら開き直す。
pub fn keep_connected<B: LinkBackend>(backend: &mut B, status: &LinkStatus) {
    let mut delay = FIRST_RETRY_DELAY;
    let mut generation = 0;

    loop {
        generation += 1;
        match backend.open(generation) {
            Ok(stream) => {
                status.set_connected();
                let opened_at = backend.now();
                let error = loop {
                    match backend.wait(None) {
                        LinkEvent::Stop => return,
                        LinkEvent::Failed {
                            generation: failed,
                            message,
                        } if failed == generation => break message,
                        // 開き直す前のストリームから遅れて届いたエラーは無視する。
                        LinkEvent::Failed { .. } | LinkEvent::TimedOut => {}
                    }
                };
                status.set_disconnected(&error);
                drop(stream);
                if backend.now().saturating_sub(opened_at) >= STABLE_UPTIME {
                    delay = FIRST_RETRY_DELAY;
                }
            }
            Err(error) => status.set_disconnected(&error),
        }

        let retry_at = backend.now() + delay;
        loop {
            let left = retry_at.saturating_sub(backend.now());
            if left.is_zero() {
                break;
            }
            match backend.wait(Some(left)) {
                LinkEvent::Stop => return,
                LinkEvent::TimedOut => break,
                LinkEvent::Failed { .. } => {}
            }
        }
        delay = (delay * 2).min(MAX_RETRY_DELAY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    /// 開いている間だけ数えられるストリームの代わり。
    struct FakeStream(Rc<Cell<u32>>);

    impl Drop for FakeStream {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }

    /// 開く試みの結果と、開いてから途切れるまでの時間を順に返す。使い切ったら終了する。
    struct Script<'a> {
        status: &'a LinkStatus,
        attempts: VecDeque<Result<Duration, &'static str>>,
        failing: Option<(u64, Duration)>,
        clock: Duration,
        open_streams: Rc<Cell<u32>>,
        opened_at: Vec<Duration>,
        connected_seen: Vec<bool>,
    }

    impl<'a> Script<'a> {
        fn new(status: &'a LinkStatus, attempts: &[Result<Duration, &'static str>]) -> Self {
            Self {
                status,
                attempts: attempts.iter().copied().collect(),
                failing: None,
                clock: Duration::ZERO,
                open_streams: Rc::new(Cell::new(0)),
                opened_at: Vec::new(),
                connected_seen: Vec::new(),
            }
        }

        fn gaps_ms(&self) -> Vec<u128> {
            self.opened_at
                .windows(2)
                .map(|w| (w[1] - w[0]).as_millis())
                .collect()
        }
    }

    impl LinkBackend for Script<'_> {
        type Stream = FakeStream;

        fn open(&mut self, generation: u64) -> Result<FakeStream, String> {
            assert_eq!(
                self.open_streams.get(),
                0,
                "前のストリームを閉じてから開き直す"
            );
            self.opened_at.push(self.clock);
            match self.attempts.pop_front() {
                Some(Ok(uptime)) => {
                    self.failing = Some((generation, uptime));
                    self.open_streams.set(1);
                    Ok(FakeStream(Rc::clone(&self.open_streams)))
                }
                Some(Err(err)) => Err(err.to_string()),
                None => Err("試みの終わり".to_string()),
            }
        }

        fn wait(&mut self, timeout: Option<Duration>) -> LinkEvent {
            self.connected_seen.push(self.status.is_connected());
            if let Some(timeout) = timeout {
                if self.attempts.is_empty() {
                    return LinkEvent::Stop;
                }
                self.clock += timeout;
                return LinkEvent::TimedOut;
            }
            let (generation, uptime) = self.failing.take().expect("open stream");
            self.clock += uptime;
            LinkEvent::Failed {
                generation,
                message: "切断".to_string(),
            }
        }

        fn now(&self) -> Duration {
            self.clock
        }
    }

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn reopens_after_the_device_disappears_and_clears_the_error() {
        let status = LinkStatus::default();
        assert!(!status.is_connected());
        let mut script = Script::new(&status, &[Ok(MINUTE), Err("なし"), Ok(MINUTE), Ok(MINUTE)]);
        keep_connected(&mut script, &status);

        // 接続、切断後の待ち、失敗後の待ち、接続、切断後の待ち、接続、切断。
        assert_eq!(
            script.connected_seen,
            [true, false, false, true, false, true, false]
        );
        assert_eq!(script.open_streams.get(), 0);
    }

    #[test]
    fn error_tells_cause_and_that_it_is_reconnecting() {
        let status = LinkStatus::default();
        keep_connected(&mut Script::new(&status, &[Err("デバイスなし")]), &status);
        let message = status.error_message().expect("error");
        assert!(message.contains("デバイスなし"));
        assert!(message.contains("自動で再接続"));

        status.set_connected();
        assert_eq!(status.error_message(), None);
    }

    #[test]
    fn waits_longer_after_each_failure_up_to_the_limit() {
        let status = LinkStatus::default();
        let mut script = Script::new(&status, &[Err("なし"); 7]);
        keep_connected(&mut script, &status);
        assert_eq!(script.gaps_ms(), [500, 1000, 2000, 4000, 5000, 5000]);
    }

    #[test]
    fn stable_connection_resets_the_delay_but_flapping_one_does_not() {
        let status = LinkStatus::default();
        let flap = Duration::from_millis(100);
        let mut script = Script::new(&status, &[Ok(flap), Ok(flap), Ok(MINUTE), Ok(flap)]);
        keep_connected(&mut script, &status);
        assert_eq!(script.gaps_ms(), [600, 1100, 60_500]);
    }

    #[test]
    fn late_error_from_a_replaced_stream_does_not_disconnect_the_new_one() {
        struct Late {
            events: VecDeque<LinkEvent>,
            opened: u64,
        }
        impl LinkBackend for Late {
            type Stream = ();
            fn open(&mut self, generation: u64) -> Result<(), String> {
                self.opened = generation;
                Ok(())
            }
            fn wait(&mut self, _: Option<Duration>) -> LinkEvent {
                self.events.pop_front().unwrap_or(LinkEvent::Stop)
            }
            fn now(&self) -> Duration {
                Duration::ZERO
            }
        }
        let failed = |generation| LinkEvent::Failed {
            generation,
            message: "切断".to_string(),
        };
        let status = LinkStatus::default();
        let mut late = Late {
            events: VecDeque::from([failed(1), LinkEvent::TimedOut, failed(1), failed(1)]),
            opened: 0,
        };
        keep_connected(&mut late, &status);
        assert_eq!(late.opened, 2);
        assert!(status.is_connected());
    }
}
