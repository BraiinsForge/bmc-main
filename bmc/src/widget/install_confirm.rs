// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

//! Asks the person at the device to allow an install a widget requested.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;

use tokio::sync::{Mutex, OwnedMutexGuard, mpsc, oneshot};
use tokio::time::Instant;
use tracing::warn;
use uuid::Uuid;

use crate::compositor::{
    Compositor, InstallAnswer, InstallConfirmAnswer, InstallPrompt, WidgetChange,
};

/// How long the prompt waits for an answer before the install counts as refused.
pub(crate) const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

/// How soon after a refusal a request from the same app counts as asking again.
pub(crate) const REPEAT_WINDOW: Duration = Duration::from_mins(1);

/// How long a blocked app's requests are refused without asking.
/// A file install holds the upgrade gate while it asks,
/// so an app asking again and again could otherwise keep firmware upgrades waiting for good.
pub(crate) const BLOCK_DURATION: Duration = Duration::from_hours(1);

/// The widget asking to install; its app's `uid` is what a block holds back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requester {
    pub uid: Uuid,
    pub name: String,
}

/// Why a request may not ask now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Another prompt is on screen.
    Busy,
    /// The requesting app is blocked from asking.
    Blocked,
}

#[derive(Debug)]
enum Outcome {
    Answered(InstallAnswer),
    TimedOut,
    /// The prompt could not be shown, so the user never saw it.
    NotShown,
}

#[derive(Debug, Default)]
struct History {
    last_refusal: Option<Instant>,
    blocked_until: Option<Instant>,
}

impl History {
    /// Whether a request at `now` comes within [`REPEAT_WINDOW`] of the last refusal.
    fn repeated(&self, now: Instant) -> bool {
        self.last_refusal
            .is_some_and(|at| now.duration_since(at) < REPEAT_WINDOW)
    }

    fn blocked(&self, now: Instant) -> bool {
        self.blocked_until.is_some_and(|until| now < until)
    }
}

type Waiting = Arc<StdMutex<Option<(u32, oneshot::Sender<InstallAnswer>)>>>;

pub(crate) struct InstallConfirm {
    compositor: Arc<dyn Compositor>,
    turn: Arc<Mutex<()>>,
    histories: StdMutex<HashMap<Uuid, History>>,
    waiting: Waiting,
    next_id: AtomicU32,
}

impl InstallConfirm {
    /// Routes each answer from `answers` to the prompt it names.
    pub(crate) fn new(
        compositor: Arc<dyn Compositor>,
        mut answers: mpsc::UnboundedReceiver<InstallConfirmAnswer>,
    ) -> Self {
        let waiting: Waiting = Arc::default();
        let routed = Arc::clone(&waiting);
        tokio::spawn(async move {
            while let Some(answer) = answers.recv().await {
                let mut waiting = routed.lock().expect("BUG: waiting prompt lock poisoned");
                match waiting.take() {
                    Some((request_id, reply)) if request_id == answer.request_id => {
                        // The asker may have timed out meanwhile; nobody is left to tell.
                        let _ = reply.send(answer.answer);
                    }
                    other => {
                        *waiting = other;
                        warn!(
                            answer.request_id,
                            "an install answer names no waiting prompt"
                        );
                    }
                }
            }
        });
        Self {
            compositor,
            turn: Arc::default(),
            histories: StdMutex::default(),
            waiting,
            next_id: AtomicU32::new(1),
        }
    }

    /// The one prompt's turn for `requester`, held until its answer, or why it may not ask.
    pub(crate) fn reserve(self: &Arc<Self>, requester: Requester) -> Result<PromptTurn, Refusal> {
        if self.is_blocked(requester.uid) {
            return Err(Refusal::Blocked);
        }
        let turn = Arc::clone(&self.turn)
            .try_lock_owned()
            .map_err(|_| Refusal::Busy)?;
        if self.is_blocked(requester.uid) {
            return Err(Refusal::Blocked);
        }
        Ok(PromptTurn {
            confirm: Arc::clone(self),
            requester,
            _turn: turn,
        })
    }

    /// Whether `uid`'s requests are refused without asking.
    pub(crate) fn is_blocked(&self, uid: Uuid) -> bool {
        self.histories()
            .get(&uid)
            .is_some_and(|history| history.blocked(Instant::now()))
    }

    fn histories(&self) -> MutexGuard<'_, HashMap<Uuid, History>> {
        self.histories
            .lock()
            .expect("BUG: install history lock poisoned")
    }

    async fn ask(&self, requester: Requester, name: String, change: WidgetChange) -> bool {
        let repeated = self
            .histories()
            .get(&requester.uid)
            .is_some_and(|history| history.repeated(Instant::now()));
        let prompt = InstallPrompt {
            request_id: self.next_id.fetch_add(1, Ordering::Relaxed),
            name,
            change,
            requester: requester.name,
            timeout: ANSWER_TIMEOUT,
            offer_block: repeated,
        };
        let outcome = self.answer(prompt).await;
        let now = Instant::now();
        let mut histories = self.histories();
        match outcome {
            Outcome::Answered(InstallAnswer::Accept) => {
                histories.remove(&requester.uid);
                return true;
            }
            // A prompt that did not offer the block cannot cause one.
            Outcome::Answered(InstallAnswer::DeclineAndBlock) if repeated => {
                histories.entry(requester.uid).or_default().blocked_until =
                    Some(now + BLOCK_DURATION);
            }
            Outcome::Answered(InstallAnswer::Decline | InstallAnswer::DeclineAndBlock)
            | Outcome::TimedOut => {
                histories.entry(requester.uid).or_default().last_refusal = Some(now);
            }
            Outcome::NotShown => {}
        }
        false
    }

    /// How `prompt` ended: answered, or unanswered once [`ANSWER_TIMEOUT`] passes.
    async fn answer(&self, prompt: InstallPrompt) -> Outcome {
        let request_id = prompt.request_id;
        let (reply, answer) = oneshot::channel();
        *self
            .waiting
            .lock()
            .expect("BUG: waiting prompt lock poisoned") = Some((request_id, reply));
        if let Err(error) = self.compositor.ask_install_confirmation(prompt) {
            warn!(%error, "could not show the install prompt");
            self.forget(request_id);
            return Outcome::NotShown;
        }
        if let Ok(Ok(answer)) = tokio::time::timeout(ANSWER_TIMEOUT, answer).await {
            return Outcome::Answered(answer);
        }
        if let Err(error) = self.compositor.withdraw_install_confirmation(request_id) {
            warn!(%error, "could not withdraw the install prompt");
        }
        self.forget(request_id);
        Outcome::TimedOut
    }

    fn forget(&self, request_id: u32) {
        let mut waiting = self
            .waiting
            .lock()
            .expect("BUG: waiting prompt lock poisoned");
        if waiting.as_ref().is_some_and(|(id, _)| *id == request_id) {
            *waiting = None;
        }
    }
}

/// The right to show the one prompt, from the request that will ask until its answer.
pub(crate) struct PromptTurn {
    confirm: Arc<InstallConfirm>,
    requester: Requester,
    _turn: OwnedMutexGuard<()>,
}

impl PromptTurn {
    /// Whether the user allowed `change` to `name`. Silence until [`ANSWER_TIMEOUT`] is a no.
    pub(crate) async fn ask(self, name: String, change: WidgetChange) -> bool {
        self.confirm.ask(self.requester, name, change).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::testing::RecordingCompositor;
    use crate::compositor::{InstallAnswer, InstallOrigin};

    struct Fixture {
        confirm: Arc<InstallConfirm>,
        compositor: Arc<RecordingCompositor>,
        answers: mpsc::UnboundedSender<InstallConfirmAnswer>,
    }

    impl Fixture {
        fn new() -> Self {
            let (answers, rx) = mpsc::unbounded_channel();
            let compositor = Arc::new(RecordingCompositor::default());
            let confirm = Arc::new(InstallConfirm::new(
                Arc::clone(&compositor) as Arc<dyn Compositor>,
                rx,
            ));
            Self {
                confirm,
                compositor,
                answers,
            }
        }

        fn prompts(&self) -> Vec<InstallPrompt> {
            self.compositor
                .install_prompts
                .lock()
                .expect("BUG: install prompt lock poisoned")
                .clone()
        }

        fn last_prompt(&self) -> InstallPrompt {
            self.prompts()
                .pop()
                .expect("BUG: the test asked, so a prompt was shown")
        }

        /// What `ask` returns when `reply` arrives once the prompt is up.
        async fn asked_with(&self, turn: PromptTurn, reply: Option<InstallConfirmAnswer>) -> bool {
            let answering = async {
                tokio::task::yield_now().await;
                if let Some(reply) = reply {
                    self.answers.send(reply).expect("BUG: the router listens");
                }
            };
            let asked = turn.ask("Weather".to_owned(), weather_install());
            let (asked, ()) = tokio::join!(asked, answering);
            asked
        }

        /// Declines once, then blocks on the prompt that offers it.
        async fn block(&self, requester: Requester) {
            self.ask(requester.clone(), Some(InstallAnswer::Decline))
                .await;
            self.ask(requester, Some(InstallAnswer::DeclineAndBlock))
                .await;
        }

        /// Asks as `requester` and gives `reply` to the prompt shown;
        /// `None` leaves it to time out.
        async fn ask(&self, requester: Requester, reply: Option<InstallAnswer>) -> bool {
            let turn = self
                .confirm
                .reserve(requester)
                .expect("BUG: the requester may ask");
            let answering = async {
                tokio::task::yield_now().await;
                if let Some(answer) = reply {
                    let request_id = self.last_prompt().request_id;
                    self.answers
                        .send(InstallConfirmAnswer { request_id, answer })
                        .expect("BUG: the router listens");
                }
            };
            let asked = turn.ask("Weather".to_owned(), weather_install());
            let (asked, ()) = tokio::join!(asked, answering);
            asked
        }
    }

    fn app_store() -> Requester {
        Requester {
            uid: Uuid::from_u128(1),
            name: "App Store".to_owned(),
        }
    }

    fn launcher() -> Requester {
        Requester {
            uid: Uuid::from_u128(2),
            name: "Launcher".to_owned(),
        }
    }

    fn weather_install() -> WidgetChange {
        WidgetChange::Install {
            version: "1.2.0".to_owned(),
            origin: InstallOrigin::Catalogue,
        }
    }

    fn answer(request_id: u32, answer: InstallAnswer) -> InstallConfirmAnswer {
        InstallConfirmAnswer { request_id, answer }
    }

    async fn asked_with(reply: Option<InstallConfirmAnswer>) -> bool {
        let fixture = Fixture::new();
        let turn = fixture
            .confirm
            .reserve(app_store())
            .expect("BUG: nothing waits yet");
        fixture.asked_with(turn, reply).await
    }

    #[tokio::test(start_paused = true)]
    async fn an_accepted_prompt_allows_the_install() {
        assert!(asked_with(Some(answer(1, InstallAnswer::Accept))).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_declined_prompt_refuses_the_install() {
        assert!(!asked_with(Some(answer(1, InstallAnswer::Decline))).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_prompt_declined_with_a_block_refuses_the_install() {
        assert!(!asked_with(Some(answer(1, InstallAnswer::DeclineAndBlock))).await);
    }

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_prompt_refuses_the_install() {
        assert!(!asked_with(None).await);
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_to_another_prompt_allows_nothing() {
        assert!(
            !asked_with(Some(answer(2, InstallAnswer::Accept))).await,
            "an answer must name the prompt it answers"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_second_request_while_one_waits_is_busy() {
        let fixture = Fixture::new();
        let _first = fixture
            .confirm
            .reserve(app_store())
            .expect("BUG: nothing waits yet");

        assert!(matches!(
            fixture.confirm.reserve(launcher()),
            Err(Refusal::Busy)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn the_prompt_carries_the_deadline_and_requester() {
        let fixture = Fixture::new();

        fixture.ask(app_store(), Some(InstallAnswer::Accept)).await;

        let prompt = fixture.last_prompt();
        assert_eq!(
            (prompt.timeout, prompt.requester.as_str()),
            (ANSWER_TIMEOUT, "App Store")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_uninstall_prompt_carries_its_scene_count() {
        let fixture = Fixture::new();
        let turn = fixture
            .confirm
            .reserve(app_store())
            .expect("BUG: nothing waits yet");

        turn.ask("Weather".to_owned(), WidgetChange::Uninstall { scenes: 2 })
            .await;

        assert_eq!(
            fixture.last_prompt().change,
            WidgetChange::Uninstall { scenes: 2 }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_first_prompt_offers_no_block() {
        let fixture = Fixture::new();

        fixture.ask(app_store(), Some(InstallAnswer::Accept)).await;

        assert!(!fixture.last_prompt().offer_block);
    }

    #[tokio::test(start_paused = true)]
    async fn a_first_decline_lets_the_next_request_prompt() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;

        assert!(fixture.confirm.reserve(app_store()).is_ok());
        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;
        assert!(
            fixture.last_prompt().offer_block,
            "asking again at once is the second prompt in the window"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_prompt_after_the_window_offers_no_block() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;

        tokio::time::advance(REPEAT_WINDOW).await;
        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;

        assert!(!fixture.last_prompt().offer_block);
    }

    #[tokio::test(start_paused = true)]
    async fn declining_with_block_refuses_the_app_for_an_hour() {
        let fixture = Fixture::new();
        fixture.block(app_store()).await;

        assert!(matches!(
            fixture.confirm.reserve(app_store()),
            Err(Refusal::Blocked)
        ));
        let a_second = Duration::from_secs(1);
        let almost_an_hour = BLOCK_DURATION
            .checked_sub(a_second)
            .expect("BUG: a block lasts longer than a second");
        tokio::time::advance(almost_an_hour).await;
        assert!(matches!(
            fixture.confirm.reserve(app_store()),
            Err(Refusal::Blocked)
        ));
        tokio::time::advance(a_second).await;
        assert!(fixture.confirm.reserve(app_store()).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_block_answer_to_a_first_prompt_only_declines() {
        let fixture = Fixture::new();
        fixture
            .ask(app_store(), Some(InstallAnswer::DeclineAndBlock))
            .await;

        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;

        assert!(fixture.last_prompt().offer_block);
    }

    #[tokio::test(start_paused = true)]
    async fn a_block_covers_every_instance_of_the_app() {
        let fixture = Fixture::new();
        fixture.block(app_store()).await;
        let another_instance = Requester {
            name: "App Store 2".to_owned(),
            ..app_store()
        };

        assert!(matches!(
            fixture.confirm.reserve(another_instance),
            Err(Refusal::Blocked)
        ));
        assert!(fixture.confirm.reserve(launcher()).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_blocked_app_never_takes_the_turn() {
        let fixture = Fixture::new();
        fixture.block(app_store()).await;

        assert!(matches!(
            fixture.confirm.reserve(app_store()),
            Err(Refusal::Blocked)
        ));
        let launcher_turn = fixture.confirm.reserve(launcher());
        assert!(matches!(
            fixture.confirm.reserve(app_store()),
            Err(Refusal::Blocked)
        ));
        assert!(
            launcher_turn.is_ok(),
            "a blocked app must not hold the turn"
        );
        drop(launcher_turn);
        fixture.ask(launcher(), Some(InstallAnswer::Accept)).await;
        let requesters: Vec<String> = fixture
            .prompts()
            .into_iter()
            .map(|prompt| prompt.requester)
            .collect();
        assert_eq!(requesters, ["App Store", "App Store", "Launcher"]);
    }

    #[tokio::test(start_paused = true)]
    async fn one_timeout_blocks_nothing() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), None).await;

        assert!(fixture.confirm.reserve(app_store()).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn timeouts_in_a_row_block_nothing() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), None).await;
        fixture.ask(app_store(), None).await;

        assert!(
            fixture.confirm.reserve(app_store()).is_ok(),
            "only the user blocks an app, with the switch and Cancel"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_prompt_after_timeouts_in_a_row_offers_the_block() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), None).await;
        fixture.ask(app_store(), None).await;

        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;

        assert!(fixture.last_prompt().offer_block);
    }

    #[tokio::test(start_paused = true)]
    async fn an_allow_clears_the_history() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;
        fixture.ask(app_store(), Some(InstallAnswer::Accept)).await;

        fixture.ask(app_store(), Some(InstallAnswer::Accept)).await;

        assert!(!fixture.last_prompt().offer_block);
    }

    #[tokio::test(start_paused = true)]
    async fn a_prompt_that_could_not_show_offers_no_block() {
        let fixture = Fixture::new();
        fixture.compositor.fail_next_install_prompt();
        assert!(!fixture.ask(app_store(), None).await);

        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;

        assert!(!fixture.last_prompt().offer_block);
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_answer_to_a_timed_out_prompt_answers_nothing() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), None).await;
        let timed_out = fixture.last_prompt().request_id;
        let turn = fixture
            .confirm
            .reserve(launcher())
            .expect("BUG: nothing waits");
        let asked_at = Instant::now();

        let allowed = fixture
            .asked_with(turn, Some(answer(timed_out, InstallAnswer::Accept)))
            .await;

        assert!(
            !allowed && asked_at.elapsed() >= ANSWER_TIMEOUT,
            "the next prompt must wait out its own deadline"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_timed_out_prompt_records_one_refusal() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), None).await;
        let timed_out = fixture.last_prompt().request_id;
        fixture
            .answers
            .send(answer(timed_out, InstallAnswer::DeclineAndBlock))
            .expect("BUG: the router listens");
        tokio::task::yield_now().await;

        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;

        assert!(
            fixture.last_prompt().offer_block,
            "the timeout is the one refusal; the late answer adds nothing"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_counts_from_the_timeout_not_from_the_prompt() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), None).await;

        tokio::time::advance(
            REPEAT_WINDOW
                .checked_sub(Duration::from_secs(1))
                .expect("BUG: the period outlasts a second"),
        )
        .await;
        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;

        assert!(fixture.last_prompt().offer_block);
    }

    #[tokio::test(start_paused = true)]
    async fn a_block_lasts_an_hour_from_the_answer_not_from_the_prompt() {
        let fixture = Fixture::new();
        fixture.ask(app_store(), Some(InstallAnswer::Decline)).await;
        let turn = fixture
            .confirm
            .reserve(app_store())
            .expect("BUG: nothing waits yet");
        let answering = async {
            tokio::task::yield_now().await;
            let request_id = fixture.last_prompt().request_id;
            tokio::time::advance(Duration::from_secs(5)).await;
            fixture
                .answers
                .send(answer(request_id, InstallAnswer::DeclineAndBlock))
                .expect("BUG: the router listens");
        };
        let asked = turn.ask("Weather".to_owned(), weather_install());
        tokio::join!(asked, answering);

        tokio::time::advance(
            BLOCK_DURATION
                .checked_sub(Duration::from_secs(1))
                .expect("BUG: the period outlasts a second"),
        )
        .await;

        assert!(matches!(
            fixture.confirm.reserve(app_store()),
            Err(Refusal::Blocked)
        ));
    }
}
