//! The launch gate: may a completed hold start Folio?
//!
//! The same five-finger hold that would start Folio also quits it
//! (after 2 s), and asking systemd can be slow. A single check after
//! the trigger could therefore run after Folio quit, and restart it.
//! So the state is read twice, and both readings must agree:
//!
//! - early, when the fifth finger lands, finished well before Folio's
//!   own 2 s quit hold could have ended it;
//! - again at the trigger, finished within 400 ms of it.
//!
//! No process or clock access here: the caller passes both in, so a
//! slow checker can be tested without waiting.

/// The early reading must end this soon after the fifth finger lands.
/// Below Folio's 2 s quit hold (remarkable/shell/page_view.cpp) and
/// below the 1.5 s trigger, so no queued touch event is stale by then.
pub const EARLY_MAX_MS: i64 = 1000;
/// The second reading must end this soon after the trigger.
pub const TRIGGER_MAX_MS: i64 = 400;

/// `systemctl is-active` words, read together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct States {
    pub folio: String,
    pub folio_app: String,
    pub xochitl: String,
}

impl States {
    /// Fails closed: an unknown or empty state is a refusal.
    fn verdict(&self) -> Result<(), String> {
        for (unit, state) in [("folio", &self.folio), ("folio-app", &self.folio_app)] {
            if !matches!(state.as_str(), "inactive" | "failed") {
                return Err(format!("{unit} is '{state}', not inactive"));
            }
        }
        if self.xochitl != "active" {
            return Err(format!("xochitl is '{}', not active", self.xochitl));
        }
        Ok(())
    }
}

fn timed_check(
    since: i64,
    max_ms: i64,
    check: &mut dyn FnMut() -> Option<States>,
    now: &dyn Fn() -> i64,
) -> Result<(), String> {
    let states = check();
    let took = now() - since;
    if took > max_ms {
        return Err(format!(
            "the state check ended after {took} ms, over {max_ms} ms"
        ));
    }
    states
        .ok_or_else(|| "the unit states are unreadable".to_string())?
        .verdict()
}

/// Holds the early verdict of the current hold.
#[derive(Default)]
pub struct Gate {
    early: Option<Result<(), String>>,
}

impl Gate {
    /// The fifth finger landed at `t_ms`: read the state now and keep it.
    pub fn armed(
        &mut self,
        t_ms: i64,
        check: &mut dyn FnMut() -> Option<States>,
        now: &dyn Fn() -> i64,
    ) {
        self.early = Some(timed_check(t_ms, EARLY_MAX_MS, check, now));
    }

    /// The hold completed at `t_ms`. Uses up the early verdict, so one
    /// verdict never serves two holds.
    pub fn trigger(
        &mut self,
        t_ms: i64,
        check: &mut dyn FnMut() -> Option<States>,
        now: &dyn Fn() -> i64,
    ) -> Result<(), String> {
        self.early
            .take()
            .unwrap_or_else(|| Err("no early state check for this hold".to_string()))
            .map_err(|e| format!("when the fifth finger landed: {e}"))?;
        timed_check(t_ms, TRIGGER_MAX_MS, check, now).map_err(|e| format!("at the trigger: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gesture::{Action, Config, Gesture, MtEvent};
    use std::cell::Cell;

    fn states(folio: &str, app: &str, xochitl: &str) -> Option<States> {
        Some(States {
            folio: folio.into(),
            folio_app: app.into(),
            xochitl: xochitl.into(),
        })
    }

    /// One hold landing at 0 and triggering at 1500. Each check takes
    /// `early_ms` / `late_ms` and reads the world when it ends.
    fn hold(
        early_ms: i64,
        late_ms: i64,
        world: &dyn Fn(i64) -> Option<States>,
    ) -> Result<(), String> {
        let clock = Cell::new(0);
        let now = || clock.get();
        let slow = |ms: i64| {
            clock.set(clock.get() + ms);
            world(clock.get())
        };
        let mut gesture = Gesture::new(Config::default());
        let mut gate = Gate::default();
        let downs: Vec<MtEvent> = (0..5)
            .map(|slot| MtEvent::Down {
                slot,
                x: 0,
                y: 0,
                major: None,
            })
            .collect();
        assert_eq!(gesture.feed(&downs, 0), Action::Armed);
        gate.armed(0, &mut || slow(early_ms), &now);
        let t = now().max(1500);
        clock.set(t);
        assert_eq!(gesture.tick(t), Action::Launch);
        gate.trigger(t, &mut || slow(late_ms), &now)
    }

    /// Folio runs until its own 2 s quit hold, then the stock UI is back.
    fn folio_quits_at_2s(t: i64) -> Option<States> {
        if t < 2000 {
            states("inactive", "active", "inactive")
        } else {
            states("inactive", "inactive", "active")
        }
    }

    fn stock(_: i64) -> Option<States> {
        states("inactive", "inactive", "active")
    }

    #[test]
    fn stock_ui_up_and_quick_checks_launch() {
        assert_eq!(hold(80, 80, &stock), Ok(()));
        assert_eq!(hold(EARLY_MAX_MS, TRIGGER_MAX_MS, &stock), Ok(()));
    }

    #[test]
    fn the_hold_that_quits_folio_never_restarts_it() {
        // Any mix of fast and slow checks, including ones that only
        // see the world after Folio has gone.
        for early in (0..=5000).step_by(100) {
            for late in (0..=5000).step_by(100) {
                assert!(
                    hold(early, late, &folio_quits_at_2s).is_err(),
                    "restarted with early {early} ms, late {late} ms"
                );
            }
        }
    }

    #[test]
    fn slow_checks_are_refused_even_when_the_state_is_good() {
        assert!(hold(EARLY_MAX_MS + 1, 10, &stock).is_err());
        assert!(hold(10, TRIGGER_MAX_MS + 1, &stock).is_err());
    }

    #[test]
    fn both_readings_must_agree() {
        // Folio started by hand between the two readings.
        let started = |t: i64| {
            if t < 1000 {
                stock(t)
            } else {
                states("activating", "inactive", "active")
            }
        };
        assert!(hold(10, 10, &started).is_err());
    }

    #[test]
    fn only_known_good_states_pass() {
        for bad in ["active", "activating", "deactivating", "reloading", ""] {
            assert!(hold(10, 10, &|_| states(bad, "inactive", "active")).is_err());
            assert!(hold(10, 10, &|_| states("inactive", bad, "active")).is_err());
        }
        for bad in ["inactive", "activating", "deactivating", "failed", ""] {
            assert!(hold(10, 10, &|_| states("inactive", "inactive", bad)).is_err());
        }
        // A crashed Folio may be started again.
        assert_eq!(
            hold(10, 10, &|_| states("inactive", "failed", "active")),
            Ok(())
        );
        assert!(hold(10, 10, &|_| None).is_err());
    }

    #[test]
    fn an_early_verdict_serves_one_trigger_only() {
        let mut gate = Gate::default();
        assert!(gate.trigger(0, &mut || stock(0), &|| 0).is_err());
        gate.armed(0, &mut || stock(0), &|| 0);
        assert!(gate.trigger(0, &mut || stock(0), &|| 0).is_ok());
        assert!(gate.trigger(0, &mut || stock(0), &|| 0).is_err());
    }
}
