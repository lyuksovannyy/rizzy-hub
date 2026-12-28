//! Puts one request in the middle of another. Needs a database where every request has its own
//! connection: `refresh_database` runs a whole test on one.

use std::pin::Pin;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use laravel::db;
use laravel::testing::TestResponse;

type Overtaking = Pin<Box<dyn Future<Output = TestResponse> + Send>>;

/// One that takes longer waits for the overtaken request, so that goes on first.
const PATIENCE: Duration = Duration::from_millis(300);

/// Runs one request in the middle of another, right after a chosen statement of that one.
#[derive(Clone, Default)]
pub struct Overtaker {
    /// How many of the statements listened for to let pass, and what to run then.
    next: Arc<Mutex<Option<(usize, Overtaking)>>>,
    running: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl Overtaker {
    /// Counts the statements that contain one of `words`.
    pub fn listen(words: &'static [&'static str]) -> Self {
        let overtaker = Self::default();
        db::listen({
            let overtaker = overtaker.clone();
            move |query| {
                if words.iter().any(|word| query.sql.contains(word)) {
                    overtaker.count();
                }
            }
        });

        overtaker
    }

    pub fn wait_for(&self, statement: usize, request: Overtaking) {
        *self.next.lock().unwrap() = Some((statement, request));
    }

    fn count(&self) {
        let due = self.next.lock().unwrap().take_if(|(left, _)| {
            *left -= 1;
            *left == 0
        });
        let Some((_, request)) = due else { return };

        // On a thread of its own: this one is held up, and tasks the request starts need one.
        let (done, answered) = mpsc::channel();
        let running = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            runtime.unwrap().block_on(request);
            let _ = done.send(());
        });
        let _ = answered.recv_timeout(PATIENCE);
        *self.running.lock().unwrap() = Some(running);
    }

    /// Answers whether the statement was ever reached.
    pub async fn finish(&self) -> bool {
        let running = self.running.lock().unwrap().take();
        if let Some(running) = running {
            while !running.is_finished() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            running.join().expect("the overtaking request ends");
        }

        self.next.lock().unwrap().take().is_none()
    }
}
