//! Only the current, expanded generation can authorize an attempt.
use super::*;

impl<R: Resolution> RequestCoordinator<R> {
    pub(super) fn review(&mut self, review: Review, event: Event<R>, effects: &mut Vec<Effect>) {
        use Review::*;
        match (review, event) {
            (_, Event::Ui(UiEvent::Visibility { generation, held })) => {
                self.visibility(review, generation, held, effects);
            }
            (
                AwaitingFrame(g),
                Event::Ui(UiEvent::Presented {
                    generation,
                    received_at,
                }),
            ) if g == generation => {
                if self.route == Route::Local {
                    self.phase = Phase::Reviewing(AwaitingLocalReady(g));
                    effects.push(Effect::ArmLocal {
                        generation,
                        received_at,
                    });
                } else {
                    self.phase = Phase::Reviewing(AwaitingSshApproval(g));
                }
            }
            (AwaitingFrame(g), Event::Ui(UiEvent::FrameRejected(epoch))) if g == epoch => {
                if self.route == Route::Local {
                    self.interrupt(Reason::Unavailable, effects);
                } else {
                    effects.push(Effect::Ui(UiEffect::RequestFrame(g)));
                }
            }
            (AwaitingLocalReady(g), Event::Countdown(epoch, seconds)) if g == epoch => {
                effects.push(Effect::Ui(UiEffect::ShowCountdown(g, seconds)));
            }
            (AwaitingLocalReady(g), Event::LocalReady(epoch)) if g == epoch => {
                let attempt = self.attempt(g);
                self.phase = Phase::Reviewing(Preparing(attempt));
                effects.push(Effect::PrepareLocal(attempt));
            }
            (AwaitingSshApproval(g), Event::Ui(UiEvent::Approved(epoch))) if g == epoch => {
                let attempt = self.attempt(g);
                self.check(attempt, effects);
            }
            (
                AwaitingVisibility | AwaitingFrame(_) | Held(_) | AwaitingSshApproval(_),
                Event::Ui(UiEvent::Approved(_)),
            ) if self.route == Route::Ssh => {
                self.interrupt(Reason::Rejected, effects);
            }
            (Preparing(a) | DrainingPreparation(a), Event::Prepared(b, result)) if a == b => {
                match result {
                    Err(reason) => self.interrupt(reason, effects),
                    Ok(()) if matches!(review, DrainingPreparation(_)) => self.suspend(a, effects),
                    Ok(()) => self.check(a, effects),
                }
            }
            (Checking(a), Event::Lease(lease::Event::Checked(id))) if a.check == id => {
                self.phase = Phase::Reviewing(Committing(a));
                effects.push(Effect::TryCommit(a));
            }
            (DrainingCheck(a), Event::Lease(lease::Event::Checked(id))) if a.check == id => {
                self.suspend(a, effects)
            }
            (Suspending(a), Event::Suspended(b, result)) if a == b => match result {
                // The permit can be revoked before the owner sees the hold.
                // Never request another frame for that invalidated generation.
                Ok(())
                    if self
                        .visibility
                        .is_some_and(|(generation, _)| generation <= a.generation) =>
                {
                    self.phase = Phase::Reviewing(AwaitingVisibility);
                }
                Ok(()) => self.request_frame(effects),
                Err(reason) => self.interrupt(reason, effects),
            },
            (Committing(a), Event::CommitDecided(b, Commit::Invalidated)) if a == b => {
                if self.route == Route::Ssh {
                    self.interrupt(Reason::Rejected, effects);
                } else {
                    effects.push(Effect::PauseLocal);
                    self.suspend(a, effects);
                }
            }
            (Committing(a), Event::CommitDecided(b, Commit::Refused(reason))) if a == b => {
                self.interrupt(reason, effects);
            }
            _ => (),
        }
    }

    fn attempt(&mut self, generation: Generation) -> Attempt {
        self.next_check += 1;
        Attempt {
            generation,
            check: CheckId(self.next_check),
        }
    }

    fn check(&mut self, attempt: Attempt, effects: &mut Vec<Effect>) {
        self.phase = Phase::Reviewing(Review::Checking(attempt));
        effects.push(Effect::CheckLease(attempt.check));
    }

    fn suspend(&mut self, attempt: Attempt, effects: &mut Vec<Effect>) {
        self.phase = Phase::Reviewing(Review::Suspending(attempt));
        effects.push(Effect::SuspendLocal(attempt));
    }

    fn visibility(
        &mut self,
        review: Review,
        generation: Generation,
        held: bool,
        effects: &mut Vec<Effect>,
    ) {
        use Review::*;
        if self.visibility == Some((generation, held))
            || self.visibility.is_some_and(|(old, _)| generation < old)
        {
            return;
        }
        self.ui = UiLifetime::Open;
        if std::mem::take(&mut self.focus) {
            effects.push(Effect::Ui(UiEffect::Focus));
        }
        self.visibility = Some((generation, held));
        match review {
            // A prompt can be expanded again while waiting for the old H response.
            DrainingPreparation(_) | DrainingCheck(_) | Suspending(_) => (),
            Checking(_) | Committing(_) if self.route == Route::Ssh => {
                self.interrupt(Reason::Rejected, effects);
            }
            Preparing(a) | Checking(a) | Committing(a) => {
                effects.push(Effect::PauseLocal);
                match review {
                    Preparing(_) => self.phase = Phase::Reviewing(DrainingPreparation(a)),
                    Checking(_) => self.phase = Phase::Reviewing(DrainingCheck(a)),
                    _ => self.suspend(a, effects),
                }
            }
            _ => {
                if matches!(review, AwaitingLocalReady(_)) {
                    effects.push(Effect::PauseLocal);
                }
                self.request_frame(effects);
            }
        }
    }

    fn request_frame(&mut self, effects: &mut Vec<Effect>) {
        match self.visibility {
            Some((generation, false)) => {
                self.phase = Phase::Reviewing(Review::AwaitingFrame(generation));
                effects.push(Effect::Ui(UiEffect::RequestFrame(generation)));
            }
            Some((generation, true)) => self.phase = Phase::Reviewing(Review::Held(generation)),
            None => self.phase = Phase::Reviewing(Review::AwaitingVisibility),
        }
    }
}
